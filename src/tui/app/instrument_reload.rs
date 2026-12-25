use crate::instruments::last_publication_cutoff;

/// Seconds to wait after each failed download in a row. The last one repeats.
const RETRY_DELAYS: [u64; 4] = [5, 30, 120, 300];

/// When to load the instrument list next. All times are epoch seconds, so a retry
/// that comes due while the computer sleeps runs when it wakes.
#[derive(Debug)]
pub(super) struct InstrumentReload {
    /// The last publication a load was started for.
    cutoff: u64,
    failures: usize,
    retry_at: Option<u64>,
}

impl InstrumentReload {
    /// The first load starts with the session.
    pub(super) fn started(now: u64) -> Self {
        Self {
            cutoff: last_publication_cutoff(now),
            failures: 0,
            retry_at: None,
        }
    }

    /// Whether to start a load now: a new list was published, or a failed load is
    /// due again. Returns true once for each.
    pub(super) fn take_due(&mut self, now: u64) -> bool {
        let cutoff = last_publication_cutoff(now);
        let due = cutoff > self.cutoff || self.retry_at.is_some_and(|at| now >= at);
        if due {
            self.cutoff = self.cutoff.max(cutoff);
            self.retry_at = None;
        }
        due
    }

    pub(super) fn finished(&mut self, loaded: bool, now: u64) {
        if loaded {
            self.failures = 0;
            self.retry_at = None;
        } else {
            let delay = RETRY_DELAYS[self.failures.min(RETRY_DELAYS.len() - 1)];
            self.failures += 1;
            self.retry_at = Some(now + delay);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::InstrumentReload;

    // Wednesday 2026-10-07 in IST.
    const MIDNIGHT: u64 = 1_791_345_600 - 9 * 3600 - 1800;
    const HOUR: u64 = 3600;
    const NOON: u64 = MIDNIGHT + 12 * HOUR;

    #[test]
    fn the_list_reloads_when_a_new_one_is_published() {
        let mut reload = InstrumentReload::started(MIDNIGHT + 6 * HOUR + 1800);

        assert!(!reload.take_due(MIDNIGHT + 7 * HOUR - 1));
        assert!(reload.take_due(MIDNIGHT + 7 * HOUR), "07:00");
        assert!(!reload.take_due(MIDNIGHT + 7 * HOUR + 1));
        assert!(
            !reload.take_due(MIDNIGHT + 24 * HOUR),
            "midnight publishes nothing"
        );
        assert!(reload.take_due(MIDNIGHT + 31 * HOUR));
    }

    #[test]
    fn a_failed_load_is_retried_with_growing_gaps_until_one_succeeds() {
        let mut reload = InstrumentReload::started(NOON);
        let mut now = NOON;
        for delay in [5, 30, 120, 300, 300] {
            reload.finished(false, now);
            assert!(!reload.take_due(now + delay - 1), "{delay}");
            now += delay;
            assert!(reload.take_due(now), "{delay}");
            assert!(!reload.take_due(now + HOUR), "one load for each failure");
        }

        reload.finished(true, now);
        assert!(!reload.take_due(now + HOUR));
        reload.finished(false, now);
        assert!(reload.take_due(now + 5), "the gaps start over");
    }

    #[test]
    fn a_load_that_succeeds_cancels_the_retry_of_an_earlier_one() {
        let mut reload = InstrumentReload::started(NOON);
        reload.finished(false, NOON);
        reload.finished(true, NOON + 1);
        assert!(!reload.take_due(NOON + HOUR));
    }

    #[test]
    fn a_failure_at_publication_is_retried_the_same_morning() {
        let seven = MIDNIGHT + 7 * HOUR;
        let mut reload = InstrumentReload::started(MIDNIGHT);
        assert!(reload.take_due(seven));
        reload.finished(false, seven);
        assert!(reload.take_due(seven + 5));
    }
}
