use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

const CHECK: Duration = Duration::from_secs(5);

pub(crate) struct IdleClock {
    minutes: u16,
    state: Mutex<(Instant, Duration)>,
}
impl IdleClock {
    pub(crate) fn new(minutes: u16) -> Self {
        Self {
            minutes,
            state: Mutex::new((Instant::now(), Duration::from_secs(u64::from(minutes) * 60))),
        }
    }
    fn observe(&self, now: Instant, progress: bool) -> Duration {
        let mut state = self.state.lock().expect("turn clock lock");
        let elapsed = now.saturating_duration_since(state.0);
        state.0 = now;
        // A long gap between scheduled checks is machine suspension or a
        // blocked executor. Neither is evidence that the provider was idle.
        if elapsed <= CHECK * 3 {
            state.1 = state.1.saturating_sub(elapsed);
        }
        if progress && !state.1.is_zero() {
            state.1 = Duration::from_secs(u64::from(self.minutes) * 60);
        }
        state.1
    }
    pub(crate) fn progressed(&self) -> bool {
        !self.observe(Instant::now(), true).is_zero()
    }
    pub(crate) fn minutes(&self) -> u16 {
        self.minutes
    }
    pub(crate) async fn expired(&self) {
        loop {
            let left = self.observe(Instant::now(), false);
            if left.is_zero() {
                return;
            }
            tokio::time::sleep(left.min(CHECK)).await;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_progress_extends_a_live_turn_and_machine_sleep_is_discounted() {
        let clock = IdleClock::new(1);
        let mut at = clock.state.lock().unwrap().0;
        let mut step = |secs, p| {
            at += Duration::from_secs(secs);
            clock.observe(at, p).as_secs()
        };
        assert_eq!(step(12, false), 48);
        assert_eq!(step(180, false), 48);
        assert_eq!(step(12, true), 60);
        for expected in [45, 30, 15, 0] {
            assert_eq!(step(15, false), expected);
        }
        assert_eq!(step(1, true), 0);
    }
}
