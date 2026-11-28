use markdown::{ParseOptions, mdast::Node, to_mdast};
use std::ops::Range;

pub enum Presentation {
    TextList(String),
    Plain,
    Formatted,
    Filtered(String),
}

/// Block Markdown receives the wider document surface in advanced chat.
pub fn formatted_reply(text: &str) -> bool {
    static BLOCK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?m)^ {0,3}(?:(?:[-*+]|[0-9]{1,3}[.)]|#{1,6}) \S|`{3}|~{3}|> ?\S|\|? *:?-{3,}:? *\|)").unwrap()
    });
    BLOCK.is_match(text)
}

pub fn contains_table(source: &str) -> bool {
    fn table(node: &Node) -> bool {
        matches!(node, Node::Table(_))
            || node
                .children()
                .is_some_and(|children| children.iter().any(table))
    }
    source.contains('|')
        && source.contains('-')
        && to_mdast(source, &ParseOptions::gfm()).is_ok_and(|root| table(&root))
}

fn web_link(value: &str) -> bool {
    reqwest::Url::parse(value).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.has_host()
            && url.username().is_empty()
            && url.password().is_none()
    })
}

fn literal(s: &str) -> String {
    // Escape only Markdown punctuation. Newlines in image labels and link text
    // become spaces so a replacement cannot introduce a block directive.
    let mut escaped = String::new();
    for ch in s.chars() {
        if ch.is_ascii_punctuation() {
            escaped.push('\\');
        }
        escaped.push(if matches!(ch, '\r' | '\n') { ' ' } else { ch });
    }
    escaped
}

fn replacements(node: &Node, substitutions: &mut Vec<(Range<usize>, String)>) {
    let value = match node {
        Node::Html(_) => Some(" ".into()),
        Node::Definition(d) if !web_link(&d.url) => Some(" ".into()),
        Node::Image(i) => Some(literal(&i.alt)),
        Node::ImageReference(i) => Some(literal(&i.alt)),
        Node::Link(link) if !web_link(&link.url) => Some(literal(&node.to_string())),
        _ => None,
    };
    if let Some(replacement) = value
        && let Some(pos) = node.position()
    {
        substitutions.push((pos.start.offset..pos.end.offset, replacement));
        return;
    }
    if let Some(children) = node.children() {
        for child in children {
            replacements(child, substitutions);
        }
    }
}

pub fn prepare(source: &str) -> Presentation {
    let Ok(tree) = to_mdast(source, &ParseOptions::gfm()) else {
        return Presentation::Plain;
    };
    if let Node::Root(root) = &tree
        && let [Node::Paragraph(p)] = root.children.as_slice()
        && let [Node::Text(t)] = p.children.as_slice()
        && t.value == source
    {
        return Presentation::Plain;
    }
    if let Node::Root(root) = &tree
        && let [Node::List(list)] = root.children.as_slice()
    {
        let lines: Option<Vec<String>> = list
            .children
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let Node::ListItem(item) = item else {
                    return None;
                };
                let [Node::Paragraph(paragraph)] = item.children.as_slice() else {
                    return None;
                };
                let [Node::Text(text)] = paragraph.children.as_slice() else {
                    return None;
                };
                if item.checked.is_some() {
                    return None;
                }
                let prefix = if list.ordered {
                    format!("{}.", list.start.unwrap_or(1) as usize + i)
                } else {
                    "•".into()
                };
                Some(format!("{prefix}  {}", text.value))
            })
            .collect();
        if let Some(lines) = lines {
            return Presentation::TextList(lines.join(if list.spread { "\n\n" } else { "\n" }));
        }
    }
    let mut changes = Vec::new();
    replacements(&tree, &mut changes);
    if changes.is_empty() {
        return Presentation::Formatted;
    }
    let mut safe = String::with_capacity(source.len());
    let mut end = 0;
    for (range, value) in changes {
        let Some(prefix) = source.get(end..range.start) else {
            return Presentation::Plain;
        };
        safe.push_str(prefix);
        safe.push_str(&value);
        end = range.end;
    }
    let Some(tail) = source.get(end..) else {
        return Presentation::Plain;
    };
    safe.push_str(tail);
    // Adjacent replacements can change how delimiters pair. Check the exact
    // string passed to GPUI Component using its Markdown parser and options.
    let Ok(checked) = to_mdast(&safe, &ParseOptions::gfm()) else {
        return Presentation::Plain;
    };
    let mut residual = Vec::new();
    replacements(&checked, &mut residual);
    if residual.is_empty() {
        Presentation::Filtered(safe)
    } else {
        Presentation::Plain
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formats_markdown_without_loading_model_supplied_resources() {
        assert!(matches!(prepare("plain text"), Presentation::Plain));
        assert!(matches!(
            prepare("# Results\n\n|a|b|\n|-|-|\n|x|y|\n\n[docs](https://example.org)"),
            Presentation::Formatted
        ));
        let text = "**结果** ![图](file:///tmp/private) [open](custom:action) <img src='remote'>\n\n```html\n<img src='code'>\n```";
        let Presentation::Filtered(s) = prepare(text) else {
            panic!("expected filtered markdown")
        };
        assert!(s.contains("**结果** 图 open") && s.contains("<img src='code'>"));
        assert!(!s.contains("file:") && !s.contains("custom:") && !s.contains("'remote'"));
    }
}

/// Blank lines delimit chat bubbles, except within fenced code or a loose list/table.
pub fn reply_segments(text: &str) -> Vec<String> {
    // Match the reference parser's ECMAScript whitespace for pasted text.
    fn whitespace(ch: char) -> bool {
        ch == '\u{feff}' || (ch != '\u{85}' && ch.is_whitespace())
    }
    fn marker(line: &str) -> bool {
        let item = line.trim_start_matches(' ');
        if line.len() - item.len() > 3 {
            return false;
        }
        if item.starts_with('|') {
            return true;
        }
        let digits = item.bytes().take_while(u8::is_ascii_digit).count();
        let suffix = if (1..=3).contains(&digits) {
            item[digits..].strip_prefix(['.', ')'])
        } else {
            item.strip_prefix(['-', '*', '+'])
        };
        suffix.is_some_and(|s| s.starts_with(whitespace))
    }
    fn flush(lines: &mut Vec<&str>, parts: &mut Vec<String>) {
        let block = lines.join("\n");
        lines.clear();
        let block = block.trim_end_matches(whitespace);
        if block.is_empty() {
            return;
        }
        if marker(block)
            && let Some(last) = parts.last_mut()
            && last.lines().last().is_some_and(marker)
        {
            last.push_str("\n\n");
            last.push_str(block);
        } else {
            parts.push(block.to_owned());
        }
    }
    let mut parts = Vec::new();
    let mut lines = Vec::new();
    let mut fence = None;
    for line in text.split('\n') {
        let rest = line.trim_start_matches(' ');
        let delimiter = rest
            .as_bytes()
            .first()
            .copied()
            .filter(|b| line.len() - rest.len() <= 3 && matches!(b, 96 | 126))
            .and_then(|b| {
                let width = rest.bytes().take_while(|c| *c == b).count();
                (width >= 3).then_some((b, width))
            });
        if let Some((kind, width)) = fence {
            if delimiter
                .is_some_and(|(b, n)| b == kind && n >= width && rest[n..].trim_matches(whitespace).is_empty())
            {
                fence = None;
            }
        } else if let Some(delimiter) = delimiter {
            fence = Some(delimiter);
        } else if line.trim_matches(whitespace).is_empty() {
            flush(&mut lines, &mut parts);
            continue;
        }
        lines.push(line);
    }
    flush(&mut lines, &mut parts);
    parts
}

#[test]
fn conversational_blocks_preserve_fences_and_loose_lists() {
    assert_eq!(
        reply_segments("One\n\u{feff}\n-\u{feff}A\n\n- B\n\n~~~\nx\n~~~\u{feff}\n\n> quote\n\u{85}\nend"),
        ["One", "-\u{feff}A\n\n- B", "~~~\nx\n~~~", "> quote\n\u{85}\nend"]
    );
    assert_eq!(
        reply_segments("One\n\n1) A\n\n2) B\n\n~~~rs\n\ncode\n~~~\n\nTwo"),
        ["One", "1) A\n\n2) B", "~~~rs\n\ncode\n~~~", "Two"]
    );
    assert_eq!(
        reply_segments("| a |\n\n| b |\n\n~~~~\n~~~\n\nend"),
        ["| a |\n\n| b |", "~~~~\n~~~\n\nend"]
    );
}
