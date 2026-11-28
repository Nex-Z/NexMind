use regex::{Captures, Regex};
use std::sync::LazyLock;

static INLINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"`[^`\n]*`|["“”][^"“”\n]*["“”]"#).unwrap());
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"@[\p{L}\p{N}._-]+").unwrap());
static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{M}\p{N}_-]+").unwrap());

fn quoted(span: &str) -> String {
    let tags = TAG.find_iter(span).map(|m| m.as_str()).collect::<Vec<_>>();
    if tags.is_empty() {
        "quoted".to_owned()
    } else {
        tags.join(" ")
    }
}

pub(crate) fn surface(text: &str) -> String {
    let mut fence = "";
    let mut lines = Vec::new();
    for line in text.split('\n') {
        let trimmed = line.trim_start();
        if !fence.is_empty() {
            if trimmed.starts_with(fence) {
                fence = "";
            } else {
                lines.push(quoted(line));
            }
            continue;
        }
        let ticks = trimmed.bytes().take_while(|&b| b == 96).count();
        let tildes = trimmed.bytes().take_while(|&b| b == b'~').count();
        if ticks.max(tildes) >= 3 {
            fence = &trimmed[..ticks.max(tildes)];
        } else if trimmed.starts_with('>') {
            lines.push(quoted(line));
        } else {
            lines.push(
                INLINE
                    .replace_all(line, |m: &Captures| quoted(&m[0]))
                    .into_owned(),
            );
        }
    }
    lines.join("\n")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Current,
    Everyone,
}

pub fn classify(text: &str, own: Option<&str>) -> Option<Target> {
    let nfc = icu_normalizer::ComposingNormalizer::new_nfc();
    let line = nfc.normalize(&surface(text)).to_lowercase();
    let everyone = line.match_indices('@').any(|(at, _)| {
        crate::room::mention_boundary(&line, at) && crate::room::named(&line[at + 1..], "everyone")
    });
    let mut plain = line.replace("@everyone", " ");
    if let Some(name) = own.filter(|s| !s.is_empty()) {
        plain = plain.replace(&format!("@{}", nfc.normalize(name).to_lowercase()), " ");
    }
    let mut found = false;
    for word in WORD.find_iter(&plain) {
        match word.as_str() {
            "stop"
            | "halt"
            | "cancel"
            | "abort"
            | "stopp"
            | "stoppen"
            | "detener"
            | "arrêter"
            | "रोकें"
            | "interrompi"
            | "ferma"
            | "停止"
            | "중지"
            | "멈추기"
            | "zatrzymaj"
            | "parar"
            | "стоп"
            | "остановить"
            | "durdur"
            | "зупинити"
            | "dừng" => found = true,
            "now"
            | "please"
            | "right"
            | "immediately"
            | "asap"
            | "it"
            | "that"
            | "this"
            | "everything"
            | "all"
            | "alles"
            | "bitte"
            | "sofort"
            | "jetzt"
            | "todo"
            | "ahora"
            | "tout"
            | "maintenant"
            | "tutto"
            | "ora"
            | "subito"
            | "tudo"
            | "agora"
            | "wszystko"
            | "teraz"
            | "всё"
            | "все"
            | "сейчас"
            | "пожалуйста"
            | "зараз"
            | "hepsini"
            | "şimdi"
            | "lütfen" => {}
            _ => return None,
        }
    }
    found.then_some(if everyone {
        Target::Everyone
    } else {
        Target::Current
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commands_respect_quotes_names_and_unicode() {
        for line in [
            "@Ari stop now",
            "please abort!",
            "arre\u{302}ter",
            "रोकें",
            "остановить всё",
            "停止",
            "stop “@Ari”",
        ] {
            assert_eq!(classify(line, Some("Ari")), Some(Target::Current), "{line}");
        }
        for line in [
            "please",
            "stop doing that",
            "don't stop",
            "stop @Ariel",
            "@everyoneX stop",
            "“stop”",
            "> STOP",
            "`stop`",
            "~~~rs\nstop\n~~~",
            "stop-all",
            "暂停",
        ] {
            assert_eq!(classify(line, Some("Ari")), None, "{line}");
        }
        assert_eq!(classify("【@Everyone】停止", None), Some(Target::Everyone));
        assert_eq!(classify("@Ari stop", None), None);
    }
}
