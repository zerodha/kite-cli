use super::{App, charts::now_epoch};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

const TOAST_TTL: Duration = Duration::from_secs(5);

const EVENT_LOG_CAP: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastLevel {
    Info,
    Success,
    Error,
}

/// What a message is about, which decides whether it may cover a failed change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ToastSource {
    /// Something the user just did.
    Input,
    /// The result of a change to the account.
    WriteResult,
    /// Something nobody asked for just now, such as a failed refresh.
    Background,
}

#[derive(Debug)]
pub struct Toast {
    pub at: Instant,

    pub unix: u64,
    pub level: ToastLevel,
    pub text: String,
    /// Says what became of a change to the account, and was not taken yet.
    result: bool,
    /// A failed change to the account, which stays up until it has been seen.
    held: bool,
}

impl App {
    /// The row can still show what it was before the user's last change, so
    /// another change made from it would undo that one.
    pub(super) fn toast_still_changing(&mut self, what: &str) {
        self.toast(
            ToastLevel::Info,
            format!("your last change to this {what} is still loading; try again in a moment"),
        );
    }

    pub fn toast(&mut self, level: ToastLevel, text: impl Into<String>) {
        let unix = now_epoch();
        let failed = level == ToastLevel::Error;
        let result = self.toast_source == ToastSource::WriteResult;
        if self.toast_source != ToastSource::Background {
            for toast in &mut self.toasts {
                toast.held = false;
            }
        }
        self.toasts.push_back(Toast {
            at: Instant::now(),
            unix,
            level,
            text: text.into(),
            result,
            held: result && failed,
        });
        if self.toasts.len() > EVENT_LOG_CAP {
            self.toasts.pop_front();
        }
    }

    /// Lets a failed change go on the first input after it has had its full time. A
    /// window can cover it, so its time starts when the last one closes.
    pub(super) fn release_seen_failure(&mut self) {
        let covered = !self.modals.is_empty();
        for toast in self.toasts.iter_mut().filter(|toast| toast.held) {
            if covered {
                toast.at = Instant::now();
            } else {
                toast.held = toast.at.elapsed() < TOAST_TTL;
            }
        }
    }

    /// Takes the results of account changes that have not had their full time on
    /// screen, so that ending the session does not hide them.
    pub fn take_unread_results(&mut self) -> Vec<(ToastLevel, String)> {
        let unread = self.toasts.iter_mut().filter_map(|toast| {
            let result = std::mem::take(&mut toast.result);
            (result && toast.at.elapsed() < TOAST_TTL).then(|| (toast.level, toast.text.clone()))
        });
        unread.collect()
    }

    pub fn toasts(&self) -> &VecDeque<Toast> {
        &self.toasts
    }

    #[cfg(test)]
    pub fn push_event(&mut self, unix: u64, level: ToastLevel, text: &str) {
        self.toasts.push_back(Toast {
            at: Instant::now(),
            unix,
            level,
            text: text.to_string(),
            result: false,
            held: false,
        });
    }

    pub(super) fn toast_error(&mut self, text: String) {
        if should_show_error(&mut self.error_toasts, &text, Instant::now()) {
            self.toast(ToastLevel::Error, text);
        }
    }

    pub fn visible_toast(&self) -> Option<&Toast> {
        self.toasts.iter().rfind(|toast| toast.held).or_else(|| {
            self.toasts
                .back()
                .filter(|toast| toast.at.elapsed() < TOAST_TTL)
        })
    }
}

const ERROR_TOAST_DEDUP: Duration = Duration::from_secs(30);

const ERROR_TOAST_CAP: usize = 16;

fn should_show_error(seen: &mut HashMap<String, Instant>, text: &str, now: Instant) -> bool {
    if let Some(at) = seen.get(text)
        && now.duration_since(*at) < ERROR_TOAST_DEDUP
    {
        return false;
    }
    if !seen.contains_key(text)
        && seen.len() >= ERROR_TOAST_CAP
        && let Some(oldest) = seen
            .iter()
            .min_by_key(|(_, at)| **at)
            .map(|(key, _)| key.clone())
    {
        seen.remove(&oldest);
    }
    seen.insert(text.to_string(), now);
    true
}

#[cfg(test)]
mod tests {
    use super::{TOAST_TTL, should_show_error};
    use crate::tui::app::App;
    use crate::tui::app::test_support::{char_key, test_app};
    use crate::tui::data::{DataEvent, OrderReply};
    use crate::tui::event::AppEvent;
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    const UNKNOWN: &str = "outcome unknown; check the order before retrying";
    const OFFLINE: &str = "lost connection to Kite; retrying automatically";

    fn shown(app: &App) -> Option<&str> {
        app.visible_toast().map(|toast| toast.text.as_str())
    }

    fn age_toasts(app: &mut App) {
        for toast in &mut app.toasts {
            toast.at -= TOAST_TTL;
        }
    }

    fn app_after_a_failed_order() -> App {
        let mut app = test_app();
        app.on_event(AppEvent::Data(DataEvent::OrderPlaced(Err(UNKNOWN.into()))));
        app
    }

    #[tokio::test]
    async fn a_failed_refresh_does_not_hide_a_failed_order() {
        let mut app = app_after_a_failed_order();
        app.on_event(AppEvent::Data(DataEvent::Orders(Err(OFFLINE.into()))));

        assert_eq!(
            shown(&app),
            Some("order placed request failed: outcome unknown; check the order before retrying")
        );
        assert_eq!(
            app.toasts().back().map(|toast| toast.text.as_str()),
            Some(OFFLINE),
            "the log still has the later message"
        );
    }

    #[tokio::test]
    async fn a_failed_order_stays_up_until_input_after_its_full_time() {
        let mut app = app_after_a_failed_order();
        app.on_event(AppEvent::key(char_key('j')));
        assert!(shown(&app).is_some(), "an early key press dismissed it");

        age_toasts(&mut app);
        app.on_event(AppEvent::Timer);
        assert!(shown(&app).is_some(), "it left while nobody was looking");

        app.on_event(AppEvent::key(char_key('j')));
        assert_eq!(shown(&app), None);
    }

    #[tokio::test]
    async fn a_message_about_the_next_key_is_not_hidden_by_a_failed_order() {
        let mut app = app_after_a_failed_order();
        app.pending_action = true;
        app.on_event(AppEvent::key(char_key('5')));
        app.trading_disabled();
        assert_eq!(shown(&app), Some("an order action is in flight"));
    }

    #[tokio::test]
    async fn the_next_result_replaces_a_failed_order() {
        let mut app = app_after_a_failed_order();
        app.on_event(AppEvent::Data(DataEvent::OrderPlaced(Ok(OrderReply {
            order_id: "1".into(),
            slice_problems: None,
        }))));
        assert_eq!(shown(&app), Some("order placed: 1"));

        age_toasts(&mut app);
        assert_eq!(shown(&app), None, "a success does not stay up");
    }

    #[test]
    fn error_toast_dedup_suppresses_recent_alternating() {
        let mut seen: HashMap<String, Instant> = HashMap::new();
        let t0 = Instant::now();

        assert!(should_show_error(&mut seen, "a", t0));
        assert!(should_show_error(&mut seen, "b", t0));
        assert!(!should_show_error(&mut seen, "a", t0));
        assert!(!should_show_error(&mut seen, "b", t0));

        let later = t0 + Duration::from_secs(31);
        assert!(should_show_error(&mut seen, "a", later));
    }

    #[test]
    fn error_toast_dedup_caps_at_16_entries() {
        let mut seen: HashMap<String, Instant> = HashMap::new();
        let base = Instant::now();

        for i in 0..16u64 {
            let at = base + Duration::from_millis(i);
            assert!(should_show_error(&mut seen, &format!("m{i}"), at));
        }
        assert_eq!(seen.len(), 16);

        let at = base + Duration::from_millis(100);
        assert!(should_show_error(&mut seen, "m16", at));
        assert_eq!(seen.len(), 16);
        assert!(!seen.contains_key("m0"));
        assert!(seen.contains_key("m16"));
    }
}
