use std::collections::VecDeque;

const MAX_INPUT_SPANS: usize = 2_000;
const MAX_INPUT_BYTES: usize = 128 * 1024;
const MAX_OUTPUT_SPANS: usize = 500;
const SETTLE_GRACE_MS: f64 = 1_500.;

pub struct DelegationTranscript {
    input: VecDeque<(String, Span)>,
    output: VecDeque<Span>,
    consumed_through: f64,
    bytes: usize,
    overflowed: bool,
}

#[derive(Clone, Copy)]
struct Span {
    start: f64,
    end: f64,
}

pub struct DelegationRequest {
    pub text: String,
    pub without_echo: String,
}

impl Default for DelegationTranscript {
    fn default() -> Self {
        Self {
            input: VecDeque::new(),
            output: VecDeque::new(),
            consumed_through: -1.,
            bytes: 0,
            overflowed: false,
        }
    }
}

impl DelegationTranscript {
    pub fn input(&mut self, text: &str, start: Option<f64>, end: Option<f64>) {
        let start = finite(start).unwrap_or(0.);
        if self.overflowed || text.is_empty() || start <= self.consumed_through {
            return;
        }
        if text.len() > MAX_INPUT_BYTES - self.bytes || self.input.len() == MAX_INPUT_SPANS {
            // A truncated prefix could change the request's meaning.
            self.input.clear();
            self.bytes = 0;
            self.overflowed = true;
            return;
        }
        self.bytes += text.len();
        self.input.push_back((
            text.to_owned(),
            Span {
                start,
                end: finite(end).unwrap_or(0.),
            },
        ));
    }

    pub fn output(&mut self, start: Option<f64>, end: Option<f64>) {
        let Some((start, end)) = finite(start)
            .zip(finite(end))
            .filter(|(start, end)| start <= end)
        else {
            return;
        };
        if let Some(last) = self.output.back_mut()
            && start >= last.start
            && start <= last.end
        {
            last.end = last.end.max(end);
        } else {
            if self.output.len() == MAX_OUTPUT_SPANS {
                self.output.pop_front();
            }
            self.output.push_back(Span { start, end });
        }
    }

    pub fn take(&mut self, offset_ms: f64) -> DelegationRequest {
        let until = finite(Some(offset_ms)).unwrap_or(0.) + SETTLE_GRACE_MS;
        let mut text = String::new();
        let mut without_echo = String::new();
        self.input.retain(|(fragment, span)| {
            if span.start > until {
                return true;
            }
            self.consumed_through = self.consumed_through.max(span.start);
            self.bytes -= fragment.len();
            text.push_str(fragment);
            if !self
                .output
                .iter()
                .any(|output| span.start < output.end && span.end > output.start)
            {
                without_echo.push_str(fragment);
            }
            false
        });
        DelegationRequest {
            text: normalize(&text),
            without_echo: normalize(&without_echo),
        }
    }
}

fn finite(value: Option<f64>) -> Option<f64> {
    value.filter(|value| value.is_finite())
}

fn normalize(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delegation_keeps_late_tail_and_separates_echo() {
        let mut transcript = DelegationTranscript::default();
        transcript.input("Take", Some(100.), Some(300.));
        transcript.input(" a note. ", Some(320.), Some(430.));
        transcript.output(Some(450.), Some(900.));
        transcript.input("Agent echo.", Some(500.), Some(800.));
        transcript.input("Next request.", Some(3_000.), Some(3_200.));
        let first = transcript.take(500.);
        assert_eq!(first.text, "Take a note. Agent echo.");
        assert_eq!(first.without_echo, "Take a note.");
        transcript.input("Late duplicate", Some(500.), Some(800.));
        let second = transcript.take(3_000.);
        assert_eq!(second.text, "Next request.");
        assert_eq!(second.without_echo, "Next request.");
        assert!(transcript.take(9_000.).text.is_empty());
    }

    #[test]
    fn does_not_return_an_instruction_with_a_truncated_prefix() {
        let mut transcript = DelegationTranscript::default();
        transcript.input(&"x".repeat(MAX_INPUT_BYTES), Some(1.), Some(20.));
        transcript.input("incomplete suffix", Some(20.), Some(30.));
        assert!(transcript.take(30.).text.is_empty());
        transcript.input("tail after overflow", Some(40.), Some(50.));
        assert!(transcript.take(50.).text.is_empty());
    }
}
