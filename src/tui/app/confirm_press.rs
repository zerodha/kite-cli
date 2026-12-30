use super::{App, Modal, ui};
use crate::tui::event::AppEvent;
use crate::tui::form::FormViewport;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, MouseEvent, MouseEventKind};
use std::cell::Cell;
use std::time::Duration;
use tokio::time::Instant;

/// The longest wait before a held key starts to repeat, in any system's settings.
const REPEAT_DELAY: Duration = Duration::from_secs(2);
/// The longest gap between two repeats, with room for a slow connection.
const REPEAT_GAP: Duration = Duration::from_millis(250);
/// The longest time between the clicks of a double-click, in any usual setting.
const DOUBLE_CLICK: Duration = Duration::from_secs(1);

/// The latest presses that can confirm a review.
///
/// Most terminals send a held key as separate presses, and all of them send a
/// double-click as two clicks. Only the timing tells either from a press that was
/// meant for the review.
#[derive(Debug, Default)]
pub(super) struct ConfirmPresses {
    enter: Option<Instant>,
    yes: Option<Instant>,
    click: Option<Click>,
    /// When the key or click being handled came. The app can be busy with a frame
    /// then, and handle it later.
    at: Option<Instant>,
    /// How many presses have waited to confirm, to tell the end of each wait apart.
    waits: Cell<u64>,
    /// How long before the key being handled the same key came. `None` for the
    /// first one, and for a click.
    gap: Option<Duration>,
    /// The screen that the first click of a double-click hit, while a later one is
    /// handled.
    double_click: Option<ui::Surface>,
}

#[derive(Debug, Clone)]
struct Click {
    at: Instant,
    column: u16,
    row: u16,
    /// The screen that this click hit, or the first one if it is part of a
    /// double-click.
    surface: ui::Surface,
}

impl App {
    /// Handles a key that the terminal sent at `at`.
    pub(super) fn on_terminal_key(&mut self, key: KeyEvent, at: Instant) {
        let presses = &mut self.confirm_presses;
        let last = match key.code {
            KeyCode::Enter => Some(&mut presses.enter),
            KeyCode::Char('y') => Some(&mut presses.yes),
            _ => None,
        };
        presses.gap = last
            .and_then(|last| last.replace(at))
            .map(|last| at.duration_since(last));
        presses.at = Some(at);
        self.on_key(key);
        self.confirm_presses.gap = None;
        self.confirm_presses.at = None;
    }

    /// Handles a mouse event that the terminal sent at `at`.
    pub(super) fn on_terminal_mouse(&mut self, mouse: MouseEvent, at: Instant) {
        if let MouseEventKind::Down(_) = mouse.kind {
            let surface = ui::Surface::of(self);
            let presses = &mut self.confirm_presses;
            presses.double_click = presses
                .click
                .take()
                // The pointer can slip over the edge of a cell between the clicks.
                .filter(|last| {
                    at.duration_since(last.at) <= DOUBLE_CLICK
                        && mouse.column.abs_diff(last.column) <= 1
                        && mouse.row.abs_diff(last.row) <= 1
                })
                .map(|last| last.surface);
            presses.click = Some(Click {
                at,
                column: mouse.column,
                row: mouse.row,
                surface: presses.double_click.clone().unwrap_or(surface),
            });
        }
        self.confirm_presses.at = Some(at);
        self.on_mouse(mouse);
        self.confirm_presses.double_click = None;
        self.confirm_presses.at = None;
    }

    /// Whether the click being handled belongs to a double-click that was meant for
    /// another screen, which its first click closed or covered.
    pub(super) fn click_meant_for_another_screen(&self) -> bool {
        self.confirm_presses
            .double_click
            .as_ref()
            .is_some_and(|surface| *surface != ui::Surface::of(self))
    }

    /// Whether a key, or a click on its button, confirms the review it was pressed
    /// on. A held key never does, nor does a double-click, nor a press right after the
    /// review came up by itself.
    ///
    /// The second press of a key can be its first repeat. It waits for `REPEAT_GAP`,
    /// and counts if the key does not come again by then.
    pub(super) fn confirms(&self, key: KeyEvent, review: &FormViewport) -> bool {
        if key.kind == KeyEventKind::Repeat
            || self.confirm_presses.double_click.is_some()
            || !review.drawn()
            || review.just_came_up(self.confirm_presses.at.unwrap_or_else(Instant::now))
        {
            return false;
        }
        let Some(gap) = self.confirm_presses.gap.filter(|gap| *gap <= REPEAT_DELAY) else {
            return true;
        };
        if gap > REPEAT_GAP {
            let id = self.confirm_presses.waits.get().wrapping_add(1);
            self.confirm_presses.waits.set(id);
            review.wait_to_confirm(key, id);
            // This event queues behind every key that came during the wait, so a
            // slow frame cannot let it pass a repeat, as a look at the clock would.
            let events = self.events_tx.clone();
            tokio::spawn(async move {
                tokio::time::sleep(REPEAT_GAP).await;
                let _ = events.send(AppEvent::ConfirmDue(id)).await;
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

    /// Tells the open review that the terminal has taken the latest frame.
    pub(in crate::tui) fn frame_shown(&self) {
        if let Some(review) = self.open_review() {
            review.on_screen();
        }
    }

    /// Drops a press that waits to confirm, if something came after it that the
    /// press did not know about.
    pub(super) fn drop_waiting_confirm(&self) {
        if let Some(review) = self.open_review() {
            review.take_confirm(None);
        }
    }

    /// Confirms the review if the press with this `id` still waits.
    pub(super) fn settle_confirm(&mut self, id: u64) {
        if let Some(key) = self
            .open_review()
            .and_then(|review| review.take_confirm(Some(id)))
        {
            self.on_key(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{
        H, W, char_key_code, edit_ticket, hint_of, holdings_app, region_of, render, screen,
        ticket_app,
    };
    use super::super::{AlertFormFocus, App, Modal, ui};
    use crate::tui::event::{AppEvent, SessionChange};
    use crate::tui::marketwatch::{State, WatchItem};
    use crate::tui::workspace::PaneId;
    use crossterm::event::{
        KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use kiteconnect::OrderType;
    use std::time::Duration;
    use tokio::sync::mpsc;
    use tokio::time::Instant;

    const ENTER: KeyCode = KeyCode::Enter;
    const YES: KeyCode = KeyCode::Char('y');

    fn reviewable_ticket() -> Session {
        let mut app = ticket_app();
        let (events_tx, events) = mpsc::channel(64);
        app.events_tx = events_tx;
        edit_ticket(&mut app, |state| {
            state.qty = "10".into();
            state.price = "100".into();
        });
        Session {
            app,
            events,
            sent: false,
        }
    }

    /// An app with the events it sends to itself.
    struct Session {
        app: App,
        events: mpsc::Receiver<AppEvent>,
        /// Whether an order went out. `pending_action` ends with the reply.
        sent: bool,
    }

    impl Session {
        fn on_event(&mut self, event: AppEvent) {
            self.app.on_event(event);
            self.sent |= self.app.pending_action;
        }
    }

    impl std::ops::Deref for Session {
        type Target = App;
        fn deref(&self) -> &App {
            &self.app
        }
    }

    impl std::ops::DerefMut for Session {
        fn deref_mut(&mut self) -> &mut App {
            &mut self.app
        }
    }

    /// Lets time pass as the event loop does, with a frame and a timer every 10 ms.
    async fn pass(app: &mut Session, millis: u64) {
        for _ in 0..millis / 10 {
            render(app, W, H);
            tokio::time::sleep(Duration::from_millis(10)).await;
            while let Ok(event) = app.events.try_recv() {
                app.on_event(event);
            }
            app.on_event(AppEvent::Timer);
        }
        render(app, W, H);
    }

    /// Presses each key after its wait in ms, and says whether the order was sent.
    async fn sent_after(app: &mut Session, keys: &[(u64, KeyCode)]) -> bool {
        for (wait, code) in keys {
            pass(app, *wait).await;
            app.on_event(AppEvent::key(char_key_code(*code)));
        }
        pass(app, 1_000).await;
        app.sent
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
        app.on_event(AppEvent::key(char_key_code(ENTER)));
        pass(&mut app, 500).await;
        app.on_event(AppEvent::key(char_key_code(ENTER)));
        app.on_event(AppEvent::Paste("text".into()));
        app.on_event(AppEvent::Resize);
        app.on_event(AppEvent::key(char_key_code(ENTER)));
        pass(&mut app, 1_000).await;
        assert!(!app.sent);
    }

    #[tokio::test(start_paused = true)]
    async fn presses_that_arrive_together_do_not_confirm_an_undrawn_review() {
        let mut app = reviewable_ticket();
        render(&app, W, H);
        app.on_event(AppEvent::key(char_key_code(ENTER)));
        app.on_event(AppEvent::key(char_key_code(ENTER)));
        pass(&mut app, 1_000).await;
        assert!(!app.sent);
    }

    #[tokio::test(start_paused = true)]
    async fn a_key_pressed_again_confirms() {
        let mut app = reviewable_ticket();
        assert!(sent_after(&mut app, &[(0, ENTER), (400, ENTER)]).await);

        // `y` after `Enter`, and a second `Enter` after a longer look, do not wait.
        for (wait, code) in [(10, YES), (2_100, ENTER)] {
            let mut app = reviewable_ticket();
            app.on_event(AppEvent::key(char_key_code(ENTER)));
            pass(&mut app, wait).await;
            app.on_event(AppEvent::key(char_key_code(code)));
            assert!(app.sent, "{code:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_waiting_press_confirms_only_the_review_it_was_pressed_on() {
        let mut app = reviewable_ticket();
        app.on_event(AppEvent::key(char_key_code(ENTER)));
        pass(&mut app, 400).await;
        app.on_event(AppEvent::key(char_key_code(ENTER)));
        app.on_event(AppEvent::key(char_key_code(KeyCode::Esc)));
        assert!(matches!(app.modals.last(), Some(Modal::Ticket(_))));
        pass(&mut app, 1_000).await;
        assert!(!app.sent);
        assert!(matches!(app.modals.last(), Some(Modal::Ticket(_))));
    }

    /// Handles keys that came at these times in ms, and then the events that the app
    /// sent itself, all after one frame that took `busy` ms.
    async fn sent_after_slow_frame(first: u64, keys: &[u64], busy: u64) -> bool {
        let mut app = reviewable_ticket();
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        app.on_event(AppEvent::Key(char_key_code(ENTER), at(0)));
        render(&app, W, H);
        if first > 0 {
            tokio::time::sleep(Duration::from_millis(first)).await;
            app.on_event(AppEvent::Key(char_key_code(ENTER), at(first)));
        }
        // The terminal's keys and the app's own events share one queue.
        let queue = app.events_tx.clone();
        for key in keys {
            tokio::time::sleep_until(at(*key)).await;
            let key = AppEvent::Key(char_key_code(ENTER), at(*key));
            queue.try_send(key).unwrap();
        }
        tokio::time::sleep_until(at(busy)).await;
        app.on_event(AppEvent::Timer);
        pass(&mut app, 1_000).await;
        app.sent
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_frame_does_not_hide_that_a_key_is_held() {
        // The frame starts after the first repeat, and the next ones queue behind it.
        assert!(!sent_after_slow_frame(490, &[520, 550, 580], 800).await);
        // The frame of the review itself takes longer than any repeat delay.
        assert!(!sent_after_slow_frame(0, &[500, 530, 560], 3_000).await);
        // One more press during a slow frame still counts.
        assert!(sent_after_slow_frame(0, &[600], 800).await);
    }

    #[tokio::test(start_paused = true)]
    async fn a_waiting_press_is_dropped_when_the_session_ends() {
        let waiting = async || {
            let mut app = reviewable_ticket();
            app.on_event(AppEvent::key(char_key_code(ENTER)));
            pass(&mut app, 400).await;
            app.on_event(AppEvent::key(char_key_code(ENTER)));
            app
        };
        for event in [
            AppEvent::Shutdown,
            AppEvent::Session(SessionChange::Replaced),
        ] {
            let mut app = waiting().await;
            app.on_event(event);
            pass(&mut app, 1_000).await;
            assert!(!app.sent);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_reported_repeat_never_confirms() {
        let mut app = reviewable_ticket();
        app.on_event(AppEvent::key(char_key_code(ENTER)));
        pass(&mut app, 500).await;
        let repeat = KeyEvent::new_with_kind(ENTER, KeyModifiers::NONE, KeyEventKind::Repeat);
        app.on_event(AppEvent::key(repeat));
        pass(&mut app, 1_000).await;
        assert!(!app.sent, "{}", screen(&app, W, H));
    }

    fn click((column, row): (u16, u16), at: Instant) -> AppEvent {
        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        AppEvent::Mouse(mouse, at)
    }

    /// The first cell of the button that presses `code`.
    fn button(app: &App, code: KeyCode) -> (u16, u16) {
        let press = ui::HitAction::Key(char_key_code(code));
        let button = region_of(app, |action| action == press).rect;
        (button.x, button.y)
    }

    /// Clicks Review, and the same cell again after `wait` ms. Says whether the
    /// order was sent.
    async fn sent_by_two_clicks(width: u16, height: u16, order_type: OrderType, wait: u64) -> bool {
        let mut app = reviewable_ticket();
        edit_ticket(&mut app, |state| {
            state.order_type = order_type;
            state.trigger = "99".into();
        });
        render(&app, width, height);
        let review = button(&app, ENTER);
        app.on_event(click(review, Instant::now()));
        assert!(matches!(app.modals.last(), Some(Modal::Confirm(_))));
        render(&app, width, height);
        tokio::time::sleep(Duration::from_millis(wait)).await;
        app.on_event(click(review, Instant::now()));
        app.sent
    }

    #[tokio::test(start_paused = true)]
    async fn a_double_click_on_review_never_confirms_it() {
        let mut same_spot = 0;
        for width in [80, 120] {
            for height in 16..=25 {
                for order_type in [OrderType::Limit, OrderType::Market, OrderType::Sl] {
                    for wait in [80, 900] {
                        assert!(
                            !sent_by_two_clicks(width, height, order_type, wait).await,
                            "{width}x{height} {order_type:?} {wait}"
                        );
                    }
                    // A second click after a look at the review counts.
                    same_spot +=
                        usize::from(sent_by_two_clicks(width, height, order_type, 1_100).await);
                }
            }
        }
        assert!(same_spot > 0, "the two buttons never share a cell");
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_click_near_the_last_one_is_a_double_click() {
        for (away, sent) in [(0, false), (1, false), (2, true)] {
            let mut app = reviewable_ticket();
            app.on_event(AppEvent::key(char_key_code(ENTER)));
            render(&app, W, H);
            let (column, row) = button(&app, YES);
            app.on_event(click((column - away, row - 1), Instant::now()));
            app.on_event(click((column, row), Instant::now()));
            assert_eq!(app.sent, sent, "{away}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_frame_does_not_hide_a_double_click() {
        let mut app = reviewable_ticket();
        app.on_event(AppEvent::key(char_key_code(ENTER)));
        render(&app, W, H);
        let (column, row) = button(&app, YES);
        let start = Instant::now();
        app.on_event(click((column - 1, row), start));
        // The second click came during a frame that took 3 seconds.
        tokio::time::sleep(Duration::from_secs(3)).await;
        app.on_event(click((column, row), start + Duration::from_millis(200)));
        assert!(!app.sent);
    }

    /// Closes an alert form over the watchlist with a click on `Esc`, in a cell where
    /// the watchlist then draws `d`, and clicks there again after each wait in ms.
    /// Returns how many instruments are left of 3.
    async fn left_after_clicks_on_esc(waits: &[u64]) -> usize {
        let (width, height) = (120, 35);
        let mut app = reviewable_ticket();
        app.modals.clear();
        app.set_pane(PaneId::TradingWatch);
        let item = |(symbol, token): (&str, u32)| WatchItem {
            exchange: "NSE".into(),
            tradingsymbol: symbol.into(),
            instrument_token: token,
            segment: "NSE".into(),
            ..WatchItem::default()
        };
        let items = [("INFY", 1), ("TCS", 2), ("SBIN", 3)].map(item);
        app.set_watch_for_test(State::ephemeral(items.into()));
        let at = |app: &App, code, (column, row)| {
            app.hit.borrow().at(column, row).map(|region| region.action)
                == Some(ui::HitAction::Key(char_key_code(code)))
        };
        let cells = || (0..width).flat_map(|column| (0..height).map(move |row| (column, row)));
        render(&app, width, height);
        let remove: Vec<_> = cells()
            .filter(|cell| at(&app, KeyCode::Char('d'), *cell))
            .collect();
        app.on_key(char_key_code(KeyCode::Char('a')));
        // The hints of an ATO basket have `Esc` where the pane has `d`.
        app.on_key(char_key_code(KeyCode::Right));
        let Some(Modal::Alert(state)) = app.modals.last_mut() else {
            panic!("a opens the alert form");
        };
        state.focus = AlertFormFocus::Basket;
        render(&app, width, height);
        let cell = remove
            .into_iter()
            .find(|cell| at(&app, KeyCode::Esc, *cell))
            .expect("`d` is drawn where `Esc` was");

        app.on_event(click(cell, Instant::now()));
        assert!(app.modals.is_empty());
        for wait in waits {
            render(&app, width, height);
            tokio::time::sleep(Duration::from_millis(*wait)).await;
            app.on_event(click(cell, Instant::now()));
        }
        app.watch_rows_of(PaneId::TradingWatch).len()
    }

    #[tokio::test(start_paused = true)]
    async fn a_double_click_never_presses_a_button_on_the_next_screen() {
        assert_eq!(left_after_clicks_on_esc(&[100]).await, 3);
        assert_eq!(left_after_clicks_on_esc(&[300, 300, 300, 300]).await, 3);
        assert_eq!(left_after_clicks_on_esc(&[1_100]).await, 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_button_can_be_clicked_fast_on_the_same_screen() {
        let mut app = holdings_app();
        let sort = app.books.portfolio_holdings.sort();
        render(&app, 200, H);
        let key = ui::HitAction::Key(char_key_code(KeyCode::Char('S')));
        let hint = hint_of(&app, |action| action == key).rect;
        for expected in [sort.next(), sort.next().next()] {
            app.on_event(click((hint.x, hint.y), Instant::now()));
            assert_eq!(app.books.portfolio_holdings.sort(), expected);
            render(&app, 200, H);
        }
    }
}
