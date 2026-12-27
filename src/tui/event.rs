use crate::app::runtime::Runtime;
use crate::tui::data::DataEvent;
use crossterm::event::{
    Event, EventStream, KeyCode, KeyEvent, KeyEventKind, MouseButton, MouseEvent, MouseEventKind,
};
use futures_util::{Stream, StreamExt};
use kiteconnect::ticker::{TickerEvent, TickerEvents};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::Instant;

#[derive(Debug)]
pub enum AppEvent {
    Key(KeyEvent),
    Paste(String),
    Shutdown,
    Mouse(MouseEvent),
    Resize,
    Ws(TickerEvent),
    Data(DataEvent),
    Timer,
    Session(SessionChange),
}

/// How the saved session changed under a running TUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionChange {
    /// `kite auth logout` cleared it.
    SignedOut,
    /// A new login replaced it.
    Replaced,
}

/// Reports the first change to the saved access token the TUI started with,
/// checking every `every`.
pub fn spawn_session_watch(
    rt: Runtime,
    token: String,
    every: Duration,
    tx: mpsc::Sender<AppEvent>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(every);
        loop {
            interval.tick().await;
            let change = match rt.saved_access_token() {
                Ok(Some(saved)) if saved == token => continue,
                Ok(Some(_)) => SessionChange::Replaced,
                Ok(None) => SessionChange::SignedOut,
                Err(_) => continue,
            };
            let _ = tx.send(AppEvent::Session(change)).await;
            return;
        }
    })
}

pub fn spawn_terminal_events(tx: mpsc::Sender<AppEvent>) -> JoinHandle<()> {
    tokio::spawn(forward_terminal_events(EventStream::new(), tx))
}

/// The longest wait before a held key starts to repeat, in any system's settings.
const REPEAT_DELAY: Duration = Duration::from_secs(2);
/// The longest gap between two repeats, with room for a slow connection.
const REPEAT_GAP: Duration = Duration::from_millis(150);

/// Finds the repeats of a held `Enter` or `y`, so that they never confirm a review.
///
/// Most terminals send a held key as separate presses. The second one can also be
/// a real press, so it waits for `REPEAT_GAP`: only a held key sends a third by then.
/// A terminal that reports releases, as Windows does, needs no wait.
#[derive(Debug, Default)]
struct HeldKey {
    /// The last press of a key that has not come up and has no other key after it.
    last: Option<(KeyEvent, Instant)>,
    repeating: bool,
    waiting: Option<KeyEvent>,
    reports_release: bool,
}

impl HeldKey {
    /// Takes a key as the terminal sent it, and returns the ones ready to handle.
    fn on_key(&mut self, mut key: KeyEvent, now: Instant) -> Vec<KeyEvent> {
        let mut ready = Vec::new();
        if key.kind == KeyEventKind::Release {
            self.reports_release = true;
            // It came down twice and up once.
            ready.extend(self.waiting.take().map(repeat));
            self.last = None;
            return ready;
        }
        let before = self
            .last
            .take()
            .filter(|(last, _)| (last.code, last.modifiers) == (key.code, key.modifiers))
            .map(|(_, at)| now.duration_since(at));
        let close = before.is_some_and(|gap| gap <= REPEAT_GAP);
        if let Some(waiting) = self.waiting.take() {
            self.repeating = close;
            ready.push(if close { repeat(waiting) } else { waiting });
        }
        if !matches!(key.code, KeyCode::Enter | KeyCode::Char('y')) {
            self.repeating = false;
            ready.push(key);
            return ready;
        }
        self.last = Some((key, now));
        self.repeating = key.kind == KeyEventKind::Repeat
            || (self.repeating && close)
            || (self.reports_release && before.is_some());
        if self.repeating {
            key = repeat(key);
        } else if before.is_some_and(|gap| gap <= REPEAT_DELAY) {
            self.waiting = Some(key);
            return ready;
        }
        ready.push(key);
        ready
    }

    /// When the waiting key turns out to be a press of its own.
    fn due(&self) -> Option<Instant> {
        self.waiting
            .and(self.last)
            .map(|(_, at)| at + REPEAT_GAP + Duration::from_millis(1))
    }
}

fn repeat(mut key: KeyEvent) -> KeyEvent {
    key.kind = KeyEventKind::Repeat;
    key
}

async fn forward_terminal_events(
    mut stream: impl Stream<Item = std::io::Result<Event>> + Unpin,
    tx: mpsc::Sender<AppEvent>,
) {
    let mut held = HeldKey::default();
    loop {
        let due = held.due();
        let event = tokio::select! {
            // A key that has arrived decides about the waiting one before the clock does.
            biased;
            event = stream.next() => {
                let Some(Ok(event)) = event else { return };
                Some(event)
            }
            () = tokio::time::sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => None,
        };
        let mut ready: Vec<AppEvent> = Vec::new();
        match event {
            Some(Event::Key(key)) => ready.extend(
                held.on_key(key, Instant::now())
                    .into_iter()
                    .map(AppEvent::Key),
            ),
            None
            | Some(
                Event::Paste(_)
                | Event::Mouse(MouseEvent {
                    kind: MouseEventKind::Down(_),
                    ..
                }),
            ) => ready.extend(held.waiting.take().map(AppEvent::Key)),
            Some(_) => {}
        }
        if let Some(event) = event.and_then(app_event) {
            ready.push(event);
        }
        for event in ready {
            if tx.send(event).await.is_err() {
                return;
            }
        }
    }
}

/// What the TUI does with a terminal event, other than a key.
fn app_event(event: Event) -> Option<AppEvent> {
    Some(match event {
        Event::Mouse(mouse)
            if matches!(
                mouse.kind,
                MouseEventKind::Down(MouseButton::Left)
                    | MouseEventKind::Up(MouseButton::Left)
                    | MouseEventKind::ScrollUp
                    | MouseEventKind::ScrollDown
                    | MouseEventKind::Moved
                    | MouseEventKind::Drag(MouseButton::Left)
            ) =>
        {
            AppEvent::Mouse(mouse)
        }
        Event::Resize(_, _) => AppEvent::Resize,
        Event::Paste(text) => AppEvent::Paste(text),
        _ => return None,
    })
}

pub fn normalize_key(mut key: KeyEvent) -> KeyEvent {
    if key.code == crossterm::event::KeyCode::Char('h')
        && key.modifiers == crossterm::event::KeyModifiers::CONTROL
    {
        key.code = crossterm::event::KeyCode::Backspace;
        key.modifiers = crossterm::event::KeyModifiers::NONE;
    }
    key
}

pub fn is_text_key(key: KeyEvent) -> bool {
    use crossterm::event::{KeyCode, KeyModifiers};
    matches!(key.code, KeyCode::Char(character) if !character.is_control())
        && (!key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            || key
                .modifiers
                .contains(KeyModifiers::CONTROL | KeyModifiers::ALT))
}

pub fn spawn_shutdown_events(tx: mpsc::Sender<AppEvent>) -> std::io::Result<JoinHandle<()>> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate())?;
        let mut hangup = signal(SignalKind::hangup())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        Ok(tokio::spawn(async move {
            tokio::select! { _ = terminate.recv() => {}, _ = hangup.recv() => {}, _ = interrupt.recv() => {} }
            let _ = tx.send(AppEvent::Shutdown).await;
        }))
    }
    #[cfg(windows)]
    {
        let mut close = tokio::signal::windows::ctrl_close()?;
        let mut logoff = tokio::signal::windows::ctrl_logoff()?;
        let mut shutdown = tokio::signal::windows::ctrl_shutdown()?;
        let mut interrupt = tokio::signal::windows::ctrl_c()?;
        Ok(tokio::spawn(async move {
            tokio::select! { _ = close.recv() => {}, _ = logoff.recv() => {}, _ = shutdown.recv() => {}, _ = interrupt.recv() => {} }
            let _ = tx.send(AppEvent::Shutdown).await;
        }))
    }
}

pub fn spawn_timer(tx: mpsc::Sender<AppEvent>) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(250));
        loop {
            interval.tick().await;
            if tx.send(AppEvent::Timer).await.is_err() {
                return;
            }
        }
    })
}

pub fn forward_ws_events(mut rx: TickerEvents, tx: mpsc::Sender<AppEvent>) -> JoinHandle<()> {
    tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            if tx.send(AppEvent::Ws(event)).await.is_err() {
                return;
            }
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WsState {
    Connecting,
    Connected,
    Reconnecting,
    Closed,
}

#[cfg(test)]
mod tests {
    use super::{AppEvent, SessionChange, forward_terminal_events, spawn_session_watch};
    use crate::app::runtime::Runtime;
    use crate::cli::Cli;
    use clap::Parser;
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
    use std::time::Duration;

    /// Sends each key after its wait in ms, and returns the kind and the time in ms
    /// that the app sees for each.
    async fn typed(keys: Vec<(u64, KeyCode, KeyEventKind)>) -> Vec<(KeyCode, KeyEventKind, u128)> {
        let stream = futures_util::stream::unfold(keys.into_iter(), |mut keys| async move {
            let Some((wait, code, kind)) = keys.next() else {
                tokio::time::sleep(Duration::from_secs(1)).await;
                return None;
            };
            tokio::time::sleep(Duration::from_millis(wait)).await;
            let key = KeyEvent::new_with_kind(code, KeyModifiers::NONE, kind);
            Some((Ok(Event::Key(key)), keys))
        });
        let start = tokio::time::Instant::now();
        let (tx, mut rx) = tokio::sync::mpsc::channel(64);
        let forward = tokio::spawn(forward_terminal_events(Box::pin(stream), tx));
        let mut seen = Vec::new();
        while let Some(event) = rx.recv().await {
            let AppEvent::Key(key) = event else {
                panic!("{event:?}");
            };
            seen.push((key.code, key.kind, start.elapsed().as_millis()));
        }
        forward.await.unwrap();
        seen
    }

    #[tokio::test(start_paused = true)]
    async fn only_the_first_press_of_a_held_confirm_key_is_a_press() {
        use KeyEventKind::{Press, Release, Repeat};
        for code in [KeyCode::Enter, KeyCode::Char('y')] {
            // The delay and gap of: a fast X11 setup, Linux, macOS, the slowest delay,
            // and repeats with no delay at all.
            for (delay, gap) in [(200, 20), (500, 33), (500, 90), (1_900, 120), (33, 33)] {
                let mut keys = vec![(0, code, Press), (delay, code, Press)];
                keys.extend([(gap, code, Press); 5]);
                let seen = typed(keys).await;
                let kinds: Vec<_> = seen.iter().map(|(_, kind, _)| *kind).collect();
                assert_eq!(kinds[0], Press);
                assert_eq!(kinds[1..], [Repeat; 6], "{code:?} {delay} {gap}");
            }
            // Windows sends presses, then one release.
            let seen = typed(vec![
                (0, KeyCode::Down, Release),
                (0, code, Press),
                (500, code, Press),
                (33, code, Press),
                (10, code, Release),
                (90, code, Press),
            ])
            .await;
            assert_eq!(
                seen.iter().map(|(_, kind, _)| *kind).collect::<Vec<_>>(),
                [Press, Repeat, Repeat, Press]
            );
            assert_eq!(seen[3].2, 633, "a release makes the next press certain");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn separate_presses_of_a_confirm_key_stay_presses() {
        use KeyEventKind::Press;
        let enter = KeyCode::Enter;
        let seen = typed(vec![(0, enter, Press), (180, enter, Press)]).await;
        assert_eq!(seen, [(enter, Press, 0), (enter, Press, 331)]);
        let seen = typed(vec![(0, enter, Press), (2_100, enter, Press)]).await;
        assert_eq!(seen[1], (enter, Press, 2_100), "no wait after a pause");
        // Another key settles the waiting one at once, and keys keep their order.
        let y = KeyCode::Char('y');
        let seen = typed(vec![
            (0, y, Press),
            (100, y, Press),
            (50, KeyCode::Char('e'), Press),
            (10, enter, Press),
        ])
        .await;
        assert_eq!(
            seen,
            [
                (y, Press, 0),
                (y, Press, 150),
                (KeyCode::Char('e'), Press, 150),
                (enter, Press, 160),
            ]
        );
        let down = KeyCode::Down;
        let seen = typed(vec![
            (0, down, Press),
            (500, down, Press),
            (33, down, Press),
        ])
        .await;
        assert_eq!(seen[2], (down, Press, 533), "other keys repeat as before");
    }

    #[tokio::test]
    async fn the_session_watch_reports_a_cleared_or_replaced_token() {
        for (saved_after, expected) in [
            (None, SessionChange::SignedOut),
            (Some("new-token"), SessionChange::Replaced),
        ] {
            let dir = std::env::temp_dir().join(format!(
                "kite-session-watch-{}-{expected:?}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("config.json");
            let write = |token: Option<&str>| {
                std::fs::write(
                    &path,
                    serde_json::json!({ "access_token": token }).to_string(),
                )
                .unwrap();
            };
            write(Some("old-token"));
            let rt = Runtime::from_cli(
                &Cli::try_parse_from(["kite", "--config", path.to_str().unwrap()]).unwrap(),
            );
            let (tx, mut rx) = tokio::sync::mpsc::channel(1);
            let watch = spawn_session_watch(rt, "old-token".into(), Duration::from_millis(10), tx);

            tokio::time::sleep(Duration::from_millis(50)).await;
            assert!(
                rx.try_recv().is_err(),
                "an unchanged session is not reported"
            );
            write(saved_after);
            let event = rx.recv().await.expect("the change is reported");
            assert!(
                matches!(event, AppEvent::Session(change) if change == expected),
                "{event:?}"
            );
            watch.await.unwrap();
            std::fs::remove_dir_all(&dir).ok();
        }
    }
}
