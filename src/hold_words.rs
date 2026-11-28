use regex::Regex;
use std::sync::LazyLock;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Directive {
    Hold { all: bool },
    Release { all: bool },
    Unchanged,
}

static TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"@[\p{L}\p{N}._-]+|[\p{L}\p{N}_-]+").unwrap());

pub(crate) fn classify(text: &str) -> Directive {
    let line = crate::stop_words::surface(text).to_lowercase();
    let tokens: Vec<_> = TOKEN.find_iter(&line).map(|m| m.as_str()).collect();
    let all = line.match_indices('@').any(|(at, _)| {
        crate::room::mention_boundary(&line, at)
            && ["all", "everyone"]
                .iter()
                .any(|name| crate::room::named(&line[at + 1..], name))
    });
    let mut distant = false;
    for (i, &word) in tokens.iter().enumerate() {
        if !matches!(word, "stop" | "pause" | "halt") {
            continue;
        }
        let takes_object = tokens.get(i + 1).is_some_and(|t| {
            matches!(
                *t,
                "this"
                    | "that"
                    | "these"
                    | "those"
                    | "the"
                    | "a"
                    | "an"
                    | "my"
                    | "our"
                    | "your"
                    | "his"
                    | "her"
                    | "their"
                    | "its"
            )
        }) && tokens.get(i + 2).is_some_and(|t| {
            !t.starts_with('@')
                && !matches!(
                    *t,
                    "now"
                        | "please"
                        | "right"
                        | "immediately"
                        | "asap"
                        | "work"
                        | "task"
                        | "job"
                        | "turn"
                        | "run"
                        | "reply"
                )
        });
        if takes_object {
            continue;
        }
        if tokens[i.saturating_sub(2)..(i + 3).min(tokens.len())]
            .iter()
            .any(|t| t.starts_with('@'))
        {
            return Directive::Hold { all };
        }
        distant = true;
    }
    if distant {
        return Directive::Unchanged;
    }
    let mut words = tokens.iter().map(|t| t.trim_start_matches('@'));
    let resume = matches!(words.next(), Some("resume" | "retomar" | "retome"))
        && words.all(|t| matches!(t, "all" | "everyone" | "please" | "todos" | "por" | "favor"));
    Directive::Release { all: all || resume }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn channel_hold_classification() {
        for (text, expected) in [
            ("stop @Scout", Directive::Hold { all: false }),
            ("@Scout please halt", Directive::Hold { all: false }),
            ("@New Bot pause", Directive::Hold { all: false }),
            ("@all stop", Directive::Hold { all: true }),
            ("@Scout stop this bridge", Directive::Release { all: false }),
            ("@Scout pause your work", Directive::Hold { all: false }),
            ("@Scout go, das ist halt ein Test", Directive::Unchanged),
            (
                "@Scout look:\n~~~\nstop\n~~~",
                Directive::Release { all: false },
            ),
            (
                "> stop @Scout\nwhat happened?",
                Directive::Release { all: false },
            ),
            ("retome, por favor", Directive::Release { all: true }),
            ("resume the deploy", Directive::Release { all: false }),
            ("hi me@all.test", Directive::Release { all: false }),
            ("@everyone resume", Directive::Release { all: true }),
            ("@allison hi", Directive::Release { all: false }),
        ] {
            assert_eq!(classify(text), expected, "{text}");
        }
    }
}
