/// The WorkBuddy gateway sometimes embeds a leading reasoning block in the
/// content stream. Its per-response marker can cross arbitrary SSE boundaries.
pub(crate) struct ModelText {
    phase: Phase,
    pending: String,
}
enum Phase {
    Prefix,
    Reasoning(String),
    Body,
}
impl ModelText {
    pub(crate) fn new(workbuddy: bool) -> Self {
        Self {
            phase: if workbuddy {
                Phase::Prefix
            } else {
                Phase::Body
            },
            pending: String::new(),
        }
    }
    pub(crate) fn push(&mut self, text: &str) -> Option<String> {
        if matches!(self.phase, Phase::Body) {
            return Some(text.to_owned());
        }
        self.pending.push_str(text);
        if matches!(self.phase, Phase::Prefix) {
            let prefix = self.pending.trim_start();
            let tag = prefix.split_once('>').map(|(s, _)| s);
            let valid = |s: &str| {
                s == "<think"
                    || s.strip_prefix("<think:").is_some_and(|salt| {
                        salt.len() == 8 && salt.bytes().all(|b| b.is_ascii_hexdigit())
                    })
            };
            if let Some(tag) = tag.filter(|s| valid(s)) {
                let end = self.pending.len() - prefix.len() + tag.len() + 1;
                self.phase = Phase::Reasoning(format!("</{}>", &tag[1..]));
                self.pending.drain(..end);
            } else {
                let partial = "<think>".starts_with(prefix)
                    || "<think:".starts_with(prefix)
                    || prefix
                        .strip_prefix("<think:")
                        .is_some_and(|s| s.len() <= 8 && s.bytes().all(|b| b.is_ascii_hexdigit()));
                if partial && self.pending.len() <= 128 {
                    return None;
                }
                self.phase = Phase::Body;
                return Some(std::mem::take(&mut self.pending));
            }
        }
        let Phase::Reasoning(end) = &self.phase else {
            return None;
        };
        if let Some(at) = self.pending.find(end) {
            let visible = self.pending.split_off(at + end.len());
            self.pending.clear();
            self.phase = Phase::Body;
            return (!visible.is_empty()).then_some(visible);
        }
        // Only a suffix matching a partial closing delimiter must cross events.
        let keep = (1..end.len())
            .rev()
            .find(|n| self.pending.ends_with(&end[..*n]))
            .unwrap_or(0);
        self.pending.drain(..self.pending.len() - keep);
        None
    }
    pub(crate) fn finish(&mut self) -> Option<String> {
        (matches!(self.phase, Phase::Prefix) && !self.pending.is_empty())
            .then(|| std::mem::take(&mut self.pending))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gateway_preamble_is_removed_at_every_chunk_boundary() {
        let text = " <think:ab12cd34>sample</think:ab12cd34>Answer";
        for split in 0..=text.len() {
            let mut f = ModelText::new(true);
            let output = [f.push(&text[..split]), f.push(&text[split..]), f.finish()]
                .into_iter()
                .flatten()
                .collect::<String>();
            assert_eq!(output, "Answer");
        }
        let mut f = ModelText::new(true);
        assert_eq!(
            f.push("Show <think> as markup").as_deref(),
            Some("Show <think> as markup")
        );
        let mut f = ModelText::new(true);
        assert!(f.push("<think>partial").is_none());
        assert!(f.finish().is_none());
        let mut f = ModelText::new(false);
        assert_eq!(f.push("<think>literal").as_deref(), Some("<think>literal"));
    }
}
