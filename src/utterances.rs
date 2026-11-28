use regex::Regex;
use std::sync::LazyLock;
use unicode_segmentation::UnicodeSegmentation;

fn blocks(mut text: &str, cap: usize) -> Vec<String> {
    static KATAKANA: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[\p{scx=Katakana}\p{M}]+$").unwrap());
    let mut out = Vec::new();
    while !text.is_empty() {
        let mut units = 0;
        let end = text.char_indices().find_map(|(at, c)| {
            units += c.len_utf16();
            (units > cap).then_some(at)
        });
        let Some(end) = end else {
            out.push(text.to_owned());
            break;
        };
        let prefix = &text[..end];
        let comma = [", ", "; ", " — "]
            .iter()
            .filter_map(|sep| prefix.rfind(sep))
            .max()
            .filter(|at| prefix[..*at].encode_utf16().count() > cap / 2)
            .map(|at| at + 1);
        let cut = comma
            .or_else(|| prefix.rfind(' '))
            .filter(|n| *n > 0)
            .or_else(|| {
                let mut words = text.unicode_word_indices();
                let (start, first) = words.next()?;
                if let Some(last) = words.take_while(|(at, _)| *at <= end).last() {
                    return Some(last.0);
                }
                if !KATAKANA.is_match(first) {
                    return None;
                }
                first
                    .grapheme_indices(true)
                    .map(|(i, _)| start + i)
                    .take_while(|i| *i <= end)
                    .filter(|i| *i > 0)
                    .last()
            });
        let Some(cut) = cut else {
            out.push(text.to_owned());
            break;
        };
        let chunk = text[..cut].trim();
        if !chunk.is_empty() {
            out.push(chunk.to_owned());
        }
        text = text[cut..].trim_start();
    }
    out
}

pub(crate) fn split(text: &str) -> Vec<String> {
    static BOUNDARY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[.!?]["')\]]*\s+"#).unwrap());
    static ABBR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(?:e\.g|i\.e|etc|vs|Dr|Mr|Mrs|Ms|No|approx)$").unwrap());
    let mut start = 0;
    let mut out: Vec<String> = Vec::new();
    let mut add = |piece: &str| {
        for part in blocks(piece.trim(), 320) {
            if let Some(last) = out.last_mut() {
                let a = last.encode_utf16().take(321).count();
                let b = part.encode_utf16().take(321).count();
                if a + b < 320 && (a < 12 || b < 12) {
                    last.push(' ');
                    last.push_str(&part);
                    continue;
                }
            }
            out.push(part);
        }
    };
    for m in BOUNDARY.find_iter(text) {
        let before = &text[..m.start()];
        if before.ends_with(|c: char| c == '.' || c.is_ascii_digit())
            || ABBR.is_match(&before[before.char_indices().rev().nth(8).map_or(0, |(at, _)| at)..])
        {
            continue;
        }
        add(&text[start..m.end()]);
        start = m.end();
    }
    add(&text[start..]);
    if out
        .first()
        .is_some_and(|s| s.encode_utf16().take(91).count() > 90)
    {
        let first = blocks(&out[0], 90);
        out.splice(0..1, first);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_first_sentence_and_unspaced_graphemes() {
        assert_eq!(
            split("Dr. Mei says hello. Another long sentence here."),
            ["Dr. Mei says hello.", "Another long sentence here."]
        );
        assert_eq!(
            crate::speech::utterances("Working on it:\n\n```sh\nnpm test").unwrap(),
            ["Working on it:.", "(a shell code block)"]
        );
        assert_eq!(
            crate::speech::utterances("A heading\n=========\n\n- hello\n- bye").unwrap(),
            ["A heading. =========. hello. bye"]
        );
        let long = "word ".repeat(210);
        let p = split(long.trim());
        assert!(p[0].len() <= 90 && p.iter().all(|s| s.len() <= 320));
        assert_eq!(p.join(" "), long.trim());
        let kana = "カ\u{3099}".repeat(400);
        let p = split(&kana);
        assert_eq!(p.concat(), kana);
        assert!(
            p[0].encode_utf16().count() <= 90
                && p.iter()
                    .all(|s| s.starts_with('カ') && s.ends_with('\u{3099}'))
        );
        assert_eq!(split(&"x".repeat(405)), vec!["x".repeat(405)]);
    }
}
