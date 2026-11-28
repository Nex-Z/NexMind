use serde_json::Value;

pub const MAX_TURNS: usize = 13;

pub(crate) fn card_excerpt(goal: &str, limit: usize) -> String {
    let mut title = String::new();
    let mut units = 0;
    for word in goal.split_whitespace() {
        for c in (!title.is_empty())
            .then_some(' ')
            .into_iter()
            .chain(word.chars())
        {
            units += c.len_utf16();
            if units > limit {
                while title.encode_utf16().count() >= limit {
                    title.pop();
                }
                title.truncate(title.trim_end().len());
                title.push('…');
                return title;
            }
            title.push(c);
        }
    }
    title
}

const OPEN: &str = "<openmaus-goal>";

pub(crate) fn names_coordinator(next: &str, id: i64, name: &str) -> bool {
    let member = next.trim();
    let member = member.strip_prefix('@').unwrap_or(member);
    !member.is_empty() && (member == id.to_string() || member.to_lowercase() == name.to_lowercase())
}
const CLOSE: &str = "</openmaus-goal>";
const ESCAPED: &str = r"<\/openmaus-goal>";

#[derive(Debug, PartialEq)]
pub enum Decision {
    Continue {
        next: String,
        instruction: String,
        detail: Option<String>,
    },
    Completed(String),
    NeedsInput(String),
    Blocked(String),
}

fn payload(text: &str) -> Option<Decision> {
    let mut values = serde_json::Deserializer::from_str(text.trim_start()).into_iter::<Value>();
    let value = values.next()?.ok()?;
    let rest = &text.trim_start()[values.byte_offset()..];
    if [OPEN, CLOSE, ESCAPED, "{"]
        .iter()
        .any(|tag| rest.contains(tag))
    {
        return None;
    }
    let field = |key: &str, max| {
        let text = value[key].as_str()?.trim();
        let mut units = 0;
        (!text.is_empty()).then(|| {
            text.chars()
                .take_while(|c| {
                    units += c.len_utf16();
                    units <= max
                })
                .collect::<String>()
        })
    };
    let detail = field("detail", 500);
    match value["status"].as_str()? {
        "continue" => Some(Decision::Continue {
            next: field("next", 100)?,
            instruction: field("instruction", 2000)?,
            detail,
        }),
        "completed" => Some(Decision::Completed(detail?)),
        "needs-input" => Some(Decision::NeedsInput(detail?)),
        "blocked" => Some(Decision::Blocked(detail?)),
        _ => None,
    }
}

pub fn parse(text: &str) -> (String, Option<Decision>) {
    let end = [text.rfind(CLOSE), text.rfind(ESCAPED)]
        .into_iter()
        .flatten()
        .max();
    let decision = end
        .and_then(|end| {
            let start = text[..end].rfind(OPEN)? + OPEN.len();
            payload(&text[start..end])
        })
        .or_else(|| {
            let (prefix, tail) = text.split_once(OPEN)?;
            if tail.contains(OPEN) || !prefix.rsplit(['\n', '\r']).next()?.trim().is_empty() {
                return None;
            }
            payload(tail)
        });
    (visible_text(text), decision)
}

pub fn stream_preview(text: &str) -> String {
    // A frame can end inside the opening marker, before it can be recognized.
    let text = match text.rfind('<') {
        Some(i)
            if [OPEN, CLOSE, ESCAPED]
                .iter()
                .any(|tag| tag.starts_with(&text[i..])) =>
        {
            &text[..i]
        }
        _ => text,
    };
    visible_text(text)
}

fn visible_text(text: &str) -> String {
    let mut visible = text.to_owned();
    while let Some((end, tag)) = [CLOSE, ESCAPED]
        .into_iter()
        .filter_map(|tag| visible.find(tag).map(|end| (end, tag)))
        .min_by_key(|p| p.0)
    {
        let start = visible[..end].rfind(OPEN).unwrap_or(end);
        visible.replace_range(start..end + tag.len(), "");
    }
    if let Some(start) = visible.find(OPEN) {
        visible.truncate(start);
    }
    visible.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_hides_decisions_at_every_frame_boundary() {
        for close in [CLOSE, ESCAPED] {
            let control =
                format!("{OPEN}{{\"status\":\"completed\",\"detail\":\"private control\"}}{close}");
            for end in 0..=control.len() {
                assert_eq!(
                    stream_preview(&format!("进度。\n{}", &control[..end])),
                    "进度。"
                );
            }
            assert_eq!(
                stream_preview(&format!("进度。{control}完成。")),
                "进度。完成。"
            );
        }
        assert_eq!(stream_preview("比较 x < y"), "比较 x < y");
        assert_eq!(parse("x <").0, "x <");
    }

    #[test]
    fn solo_assignments_resolve_only_the_coordinator() {
        for reference in ["  @rEadEr ", "@3", "3"] {
            assert!(names_coordinator(reference, 3, "Reader"));
        }
        for reference in ["@@Reader", "@", "Other", "2"] {
            assert!(!names_coordinator(reference, 3, "Reader"));
        }
    }

    #[test]
    fn last_complete_envelope_controls_the_run() {
        let (visible, decision) = parse(
            r#"Before<openmaus-goal>{"status":"blocked","detail":"old"}</openmaus-goal> after
<openmaus-goal>{"status":"completed","detail":"done"}<\/openmaus-goal>"#,
        );
        assert_eq!(visible, "Before after");
        assert_eq!(decision, Some(Decision::Completed("done".into())));
    }

    #[test]
    fn truncated_decisions_require_an_unambiguous_line() {
        let wait = r#"<openmaus-goal>{"status":"needs-input","detail":"Which file?"}"#;
        assert_eq!(
            parse(wait).1,
            Some(Decision::NeedsInput("Which file?".into()))
        );
        assert_eq!(parse(&format!("Example: {wait}")).1, None);
        assert_eq!(parse(&format!("{wait} {{}}")).1, None);
        assert_eq!(
            parse(r#"<openmaus-goal>{"status":"continue","next":"Lead"}</openmaus-goal>"#).1,
            None
        );
    }
}
