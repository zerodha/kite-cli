use crate::instruments::last_publication_cutoff;

/// Seconds to wait after each failed download in a row. The last one repeats.
const RETRY_DELAYS: [u64; 4] = [5, 30, 120, 300];

/// When to load the instrument list. One load runs at a time, so an older reply can
/// never replace a newer list or cancel its retry. All times are epoch seconds.
#[derive(Debug)]
pub(super) struct InstrumentReload {
    loading: bool,
    /// The last publication when the latest load started.
    cutoff: u64,
    failures: usize,
    /// When the latest load failed, and how long to wait after that.
    retry: Option<(u64, u64)>,
}

impl InstrumentReload {
    /// The first load starts with the session.
    pub(super) fn started(now: u64) -> Self {
        Self {
            loading: true,
            cutoff: last_publication_cutoff(now),
            failures: 0,
            retry: None,
        }
    }

    pub(super) fn is_loading(&self) -> bool {
        self.loading
    }

    /// Claims the next load for the caller, unless one is running.
    pub(super) fn start(&mut self, now: u64) -> bool {
        if self.loading {
            return false;
        }
        self.loading = true;
        self.cutoff = last_publication_cutoff(now);
        self.retry = None;
        true
    }

    /// Claims a load if a new list was published or a failed load is due again.
    pub(super) fn start_if_due(&mut self, now: u64) -> bool {
        let published = last_publication_cutoff(now) > self.cutoff;
        // The distance, so that setting the clock back does not hold up a retry.
        let retry = self
            .retry
            .is_some_and(|(failed, delay)| now.abs_diff(failed) >= delay);
        (published || retry) && self.start(now)
    }

    pub(super) fn finished(&mut self, loaded: bool, now: u64) {
        self.loading = false;
        if loaded {
            self.failures = 0;
            self.retry = None;
        } else {
            let delay = RETRY_DELAYS[self.failures.min(RETRY_DELAYS.len() - 1)];
            self.failures += 1;
            self.retry = Some((now, delay));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::InstrumentReload;

    // Wednesday 2026-10-07 in IST.
    const MIDNIGHT: u64 = 1_791_345_600 - 9 * 3600 - 1800;
    const HOUR: u64 = 3600;
    const SEVEN: u64 = MIDNIGHT + 7 * HOUR;
    const NOON: u64 = MIDNIGHT + 12 * HOUR;

    fn loaded(now: u64) -> InstrumentReload {
        let mut reload = InstrumentReload::started(now);
        reload.finished(true, now);
        reload
    }

    #[test]
    fn the_list_reloads_when_a_new_one_is_published() {
        let mut reload = loaded(SEVEN - 1800);

        assert!(!reload.start_if_due(SEVEN - 1));
        assert!(reload.start_if_due(SEVEN), "07:00");
        reload.finished(true, SEVEN + 1);
        assert!(!reload.start_if_due(SEVEN + 1));
        assert!(
            !reload.start_if_due(MIDNIGHT + 24 * HOUR),
            "midnight publishes nothing"
        );
        assert!(reload.start_if_due(SEVEN + 24 * HOUR));
    }

    #[test]
    fn a_failed_load_is_retried_with_growing_gaps_until_one_succeeds() {
        let mut reload = InstrumentReload::started(NOON);
        let mut now = NOON;
        for delay in [5, 30, 120, 300, 300] {
            reload.finished(false, now);
            assert!(!reload.start_if_due(now + delay - 1), "{delay}");
            now += delay;
            assert!(reload.start_if_due(now), "{delay}");
        }

        reload.finished(true, now);
        assert!(!reload.start_if_due(now + HOUR));
        assert!(reload.start(now));
        reload.finished(false, now);
        assert!(reload.start_if_due(now + 5), "the gaps start over");
    }

    #[test]
    fn only_one_load_runs_at_a_time() {
        let mut reload = InstrumentReload::started(NOON);
        assert!(!reload.start(NOON), "Ctrl-R during the first load");
        reload.finished(false, NOON);
        assert!(reload.start(NOON + 4), "Ctrl-R before the retry");
        assert!(!reload.start_if_due(NOON + 5), "the retry it replaced");
    }

    #[test]
    fn a_load_that_ends_after_a_publication_is_followed_by_another() {
        for loaded in [true, false] {
            let mut reload = InstrumentReload::started(SEVEN - 1);
            assert!(!reload.start_if_due(SEVEN), "still loading");
            reload.finished(loaded, SEVEN + 2);
            assert!(reload.start_if_due(SEVEN + 2), "today's list");
            reload.finished(false, SEVEN + 3);
            assert!(reload.start_if_due(SEVEN + 33), "and its retry");
        }
    }

    #[test]
    fn setting_the_clock_back_does_not_hold_up_a_retry() {
        let mut reload = InstrumentReload::started(NOON);
        reload.finished(false, NOON);
        assert!(reload.start_if_due(NOON - HOUR));
    }
}
