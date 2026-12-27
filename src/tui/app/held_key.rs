use super::{App, Modal};
use crate::tui::event::AppEvent;
use crate::tui::form::FormViewport;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use std::time::Duration;
use tokio::time::Instant;

/// The longest wait before a held key starts to repeat, in any system's settings.
const REPEAT_DELAY: Duration = Duration::from_secs(2);
/// The longest gap between two repeats, with room for a slow connection.
const REPEAT_GAP: Duration = Duration::from_millis(250);

/// The latest presses of the keys that confirm a review.
///
/// Most terminals send a held key as separate presses, so only their timing tells
/// it from a key that was pressed again.
#[derive(Debug, Default)]
pub(super) struct ConfirmPresses {
    enter: Option<Instant>,
    yes: Option<Instant>,
    /// How long before the key being handled the same key came. `None` for the
    /// first one, and for a click, which cannot repeat.
    gap: Option<Duration>,
}

impl App {
    /// Handles a key from the terminal.
    pub(super) fn on_terminal_key(&mut self, key: KeyEvent) {
        let presses = &mut self.confirm_presses;
        let last = match key.code {
            KeyCode::Enter => Some(&mut presses.enter),
            KeyCode::Char('y') => Some(&mut presses.yes),
            _ => None,
        };
        let now = Instant::now();
        presses.gap = last
            .and_then(|last| last.replace(now))
            .map(|last| now.duration_since(last));
        self.on_key(key);
        self.confirm_presses.gap = None;
    }

    /// Whether a key confirms the review it was pressed on. A held key never does.
    ///
    /// The second press of a key can be its first repeat. It waits for `REPEAT_GAP`,
    /// and counts if the key does not come again by then.
    pub(super) fn confirms(&self, key: KeyEvent, review: &FormViewport) -> bool {
        if key.kind == KeyEventKind::Repeat || !review.drawn() {
            return false;
        }
        let Some(gap) = self.confirm_presses.gap.filter(|gap| *gap <= REPEAT_DELAY) else {
            return true;
        };
        if gap > REPEAT_GAP {
            review.wait_to_confirm(key, Instant::now() + REPEAT_GAP);
            let events = self.events_tx.clone();
            tokio::spawn(async move {
                tokio::time::sleep(REPEAT_GAP).await;
                let _ = events.send(AppEvent::Timer).await;
            });
        }
        false
    }

    fn open_review(&self) -> Option<&FormViewport> {
        match self.modals.last()? {
            Modal::Confirm(review) => Some(&review.viewport),
            Modal::Alert(form) => Some(&form.viewport),
            _ => None,
        }
    }

    /// Drops a press that waits to confirm, as another key or a click came after it.
    pub(super) fn drop_waiting_confirm(&self) {
        if let Some(review) = self.open_review() {
            review.take_confirm(None);
        }
    }

    /// Confirms the review if the key that waits did not come again.
    pub(super) fn settle_confirm(&mut self) {
        if let Some(key) = self
            .open_review()
            .and_then(|review| review.take_confirm(Some(Instant::now())))
        {
            self.on_key(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{
        H, W, char_key_code, edit_ticket, render, screen, ticket_app,
    };
    use super::super::{App, Modal};
    use crate::tui::event::AppEvent;
    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
    use std::time::Duration;

    const ENTER: KeyCode = KeyCode::Enter;
    const YES: KeyCode = KeyCode::Char('y');

    fn reviewable_ticket() -> App {
        let mut app = ticket_app();
        edit_ticket(&mut app, |state| {
            state.qty = "10".to_string();
            state.price = "100".to_string();
        });
        app
    }

    /// Lets time pass as the event loop does, with a frame and a timer every 10 ms.
    async fn pass(app: &mut App, millis: u64) {
        for _ in 0..millis / 10 {
            render(app, W, H);
            tokio::time::sleep(Duration::from_millis(10)).await;
            app.on_event(AppEvent::Timer);
        }
        render(app, W, H);
    }

    /// Presses each key after its wait in ms, and says whether the order was sent.
    async fn sent_after(app: &mut App, keys: &[(u64, KeyCode)]) -> bool {
        for (wait, code) in keys {
            pass(app, *wait).await;
            app.on_event(AppEvent::Key(char_key_code(*code)));
        }
        pass(app, 1_000).await;
        app.pending_action
    }

    #[tokio::test(start_paused = true)]
    async fn a_held_key_opens_the_review_and_never_confirms_it() {
        // The delay and gap of a fast X11 setup, Linux, macOS, the slowest delay,
        // and repeats without a delay.
        for (delay, gap) in [(200, 20), (500, 30), (500, 90), (1_900, 120), (30, 30)] {
            let mut keys = vec![(0, ENTER), (delay, ENTER)];
            keys.extend([(gap, ENTER); 5]);
            let mut app = reviewable_ticket();
            assert!(!sent_after(&mut app, &keys).await, "{delay} {gap}");
            assert!(matches!(app.modals.last(), Some(Modal::Confirm(_))));
        }
        for keys in [
            // One repeat is late, as over a slow connection.
            &[(0, ENTER), (500, ENTER), (200, ENTER), (30, ENTER)][..],
            // Another key comes between two repeats.
            &[(0, ENTER), (500, ENTER), (10, KeyCode::Down), (20, ENTER)],
        ] {
            let mut app = reviewable_ticket();
            assert!(!sent_after(&mut app, keys).await, "{keys:?}");
        }

        // Another event settles nothing either.
        let mut app = reviewable_ticket();
        app.on_event(AppEvent::Key(char_key_code(ENTER)));
        pass(&mut app, 500).await;
        app.on_event(AppEvent::Key(char_key_code(ENTER)));
        app.on_event(AppEvent::Paste("text".into()));
        app.on_event(AppEvent::Resize);
        app.on_event(AppEvent::Key(char_key_code(ENTER)));
        pass(&mut app, 1_000).await;
        assert!(!app.pending_action);
    }

    #[tokio::test(start_paused = true)]
    async fn presses_that_arrive_together_do_not_confirm_an_undrawn_review() {
        let mut app = reviewable_ticket();
        render(&app, W, H);
        app.on_event(AppEvent::Key(char_key_code(ENTER)));
        app.on_event(AppEvent::Key(char_key_code(ENTER)));
        pass(&mut app, 1_000).await;
        assert!(!app.pending_action);
    }

    #[tokio::test(start_paused = true)]
    async fn a_key_pressed_again_confirms() {
        let mut app = reviewable_ticket();
        assert!(sent_after(&mut app, &[(0, ENTER), (400, ENTER)]).await);

        // `y` after `Enter`, and a second `Enter` after a longer look, do not wait.
        for (wait, code) in [(10, YES), (2_100, ENTER)] {
            let mut app = reviewable_ticket();
            app.on_event(AppEvent::Key(char_key_code(ENTER)));
            pass(&mut app, wait).await;
            app.on_event(AppEvent::Key(char_key_code(code)));
            assert!(app.pending_action, "{code:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_waiting_press_confirms_only_the_review_it_was_pressed_on() {
        let mut app = reviewable_ticket();
        app.on_event(AppEvent::Key(char_key_code(ENTER)));
        pass(&mut app, 400).await;
        app.on_event(AppEvent::Key(char_key_code(ENTER)));
        app.on_event(AppEvent::Key(char_key_code(KeyCode::Esc)));
        assert!(matches!(app.modals.last(), Some(Modal::Ticket(_))));
        pass(&mut app, 1_000).await;
        assert!(!app.pending_action);
        assert!(matches!(app.modals.last(), Some(Modal::Ticket(_))));
    }

    #[tokio::test(start_paused = true)]
    async fn a_reported_repeat_never_confirms() {
        let mut app = reviewable_ticket();
        app.on_event(AppEvent::Key(char_key_code(ENTER)));
        pass(&mut app, 500).await;
        let repeat = KeyEvent::new_with_kind(ENTER, KeyModifiers::NONE, KeyEventKind::Repeat);
        app.on_event(AppEvent::Key(repeat));
        pass(&mut app, 1_000).await;
        assert!(!app.pending_action, "{}", screen(&app, W, H));
    }
}
