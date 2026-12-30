pub(crate) mod alerts;
mod app;
mod bids;
mod candles;
pub(crate) mod data;
mod downloads;
mod event;
mod form;
pub(crate) mod format;
mod indicators;
mod instruments;
mod login;
mod marketwatch;
mod notes;
mod palette;
mod pane_state;
mod price_trail;
mod settings;
mod split;
mod subscriptions;
mod text_input;
mod ticket;
pub(crate) mod ticks;
mod ui;
mod update;
mod workspace;

use crate::app::runtime::Runtime;
use crate::cli::TuiArgs;
use crate::tui::app::{App, ToastLevel};
use crate::tui::downloads::Downloads;
use crate::tui::event::{AppEvent, SessionChange};
use crate::tui::login::LoginReason;
use crate::tui::marketwatch::{WatchId, WatchItem};
use crate::tui::notes::Pad;
use crate::util::tui_tokens;
use anyhow::{Context, Result};
use crossterm::cursor::MoveTo;
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
};
use crossterm::execute;
use crossterm::terminal::{
    Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use kiteconnect::KiteConnect;
use ratatui::Terminal;
use std::io::{self, IsTerminal, Write};
use tokio::sync::mpsc;

enum SessionExit {
    Quit,
    Relogin,
    Logout,
    SignedOut,
    Restart,
}

/// # Errors
/// Returns an error if login, client setup, terminal setup, or the session fails.
pub async fn run(rt: &Runtime, args: TuiArgs) -> Result<()> {
    let mut downloads = Downloads::default();
    let result = run_sessions(rt, &args, &mut downloads).await;
    downloads.cancel().await;
    result
}

async fn run_sessions(rt: &Runtime, args: &TuiArgs, downloads: &mut Downloads) -> Result<()> {
    if let Some(reason) = startup_login_reason(rt) {
        sign_in(rt, reason, downloads).await?;
    }

    let mut results = Vec::new();
    loop {
        let exit = run_session(rt, args, downloads, &mut results).await?;
        match exit {
            SessionExit::Quit => return Ok(()),
            SessionExit::Relogin => sign_in(rt, LoginReason::Expired, downloads).await?,
            SessionExit::Logout => {
                let end = crate::app::logout::end_session(rt).await?;
                if let Some(warning) = end.warning() {
                    eprintln!("kite: warning: {warning}");
                }
                for detail in end.details() {
                    eprintln!("kite: {detail}");
                }
                return Ok(());
            }
            SessionExit::SignedOut => sign_in(rt, LoginReason::SignedOut, downloads).await?,
            SessionExit::Restart => {}
        }
    }
}

/// Shows the sign-in screen, and downloads a missing or stale instrument list behind it.
async fn sign_in(rt: &Runtime, reason: LoginReason, downloads: &mut Downloads) -> Result<()> {
    if io::stdin().is_terminal()
        && crate::instruments::cache_path()
            .is_some_and(|path| !crate::instruments::cache_is_fresh(&path))
    {
        let uuid = rt.app_uuid()?;
        downloads.start(async move { instruments::load(&uuid).await });
    }
    login::run_login(rt, reason).await
}

/// `results` holds what became of the last changes of one session. The next
/// one shows them again, because its screen covers what was printed.
async fn run_session(
    rt: &Runtime,
    args: &TuiArgs,
    downloads: &mut Downloads,
    results: &mut Vec<(ToastLevel, String)>,
) -> Result<SessionExit> {
    let client = rt.client()?;

    let settings = settings::load();
    settings::set_theme(settings.theme());

    let tokens = tui_tokens(args.clone());
    let (watch, ephemeral) = if tokens.is_empty() {
        let user_id = rt.resolve_credentials()?.user_id.unwrap_or_default();
        let active = settings.selected_watch(&user_id).map(WatchId::from);
        (
            marketwatch::State::remote(Some(client.clone()), user_id, active),
            false,
        )
    } else {
        let rows = tokens.into_iter().map(WatchItem::from_token).collect();
        (marketwatch::State::ephemeral(rows), true)
    };

    let notes = if ephemeral {
        Pad::default()
    } else {
        notes::load()
    };

    let (events_tx, mut events_rx) = mpsc::channel::<AppEvent>(1024);

    let mut app = App::new(
        client.clone(),
        events_tx.clone(),
        watch,
        notes,
        ephemeral,
        &settings,
    );

    for (level, text) in results.drain(..) {
        app.toast(level, text);
    }

    app.uuid = rt.app_uuid()?;
    let ticker_url =
        url::Url::parse(rt.resolve_credentials()?.ticker_url()?).context("invalid ticker URL")?;
    let in_use = rt.resolve_credentials()?.access_token;
    let saved = rt
        .saved_access_token()?
        .filter(|saved| in_use.as_ref() == Some(saved));
    let mut tasks =
        spawn_session_tasks(client, ticker_url, events_tx.clone(), &mut app, &settings)?;
    let uuid = app.uuid.clone();
    let list = downloads.for_session(async move { instruments::load(&uuid).await });
    tasks.push(data::spawn_await_instruments(list, events_tx.clone()));
    if let Some(token) = saved {
        tasks.push(event::spawn_session_watch(
            rt.clone(),
            token,
            std::time::Duration::from_secs(2),
            events_tx,
        ));
    }

    let mut terminal = match setup_terminal() {
        Ok(terminal) => terminal,
        Err(error) => {
            for task in tasks {
                task.abort();
            }
            return Err(error);
        }
    };
    let result = event_loop(&mut terminal, &mut app, &mut events_rx).await;

    for task in tasks {
        task.abort();
    }

    restore_terminal(&mut terminal);

    // `eprintln!` panics when the terminal is gone, which would skip the wait.
    if let Some(notice) = app.take_exit_notice() {
        let _ = writeln!(io::stderr(), "kite: {notice}");
    }

    // Closing the window must not end the wait. Windows gives a program a few
    // more seconds only while something listens for that.
    let (hold_tx, _hold) = mpsc::channel(1);
    let hold = event::spawn_shutdown_events(hold_tx);
    let stopped = finish_writes(
        &mut app,
        &mut events_rx,
        &mut io::stderr(),
        results,
        async {
            if tokio::signal::ctrl_c().await.is_err() {
                std::future::pending::<()>().await;
            }
        },
    )
    .await;
    if let Ok(task) = hold {
        task.abort();
    }

    match result {
        Ok(SessionExit::Logout) => result,
        // Ctrl-C means stop, not sign in again.
        Ok(_) if stopped => Ok(SessionExit::Quit),
        _ => result,
    }
}

/// Waits for the changes already sent to Kite and prints what became of each.
/// Ending the session at once would drop the ones that have not left yet, such
/// as the rest of a batch. Each request has a timeout, so this ends.
///
/// Returns whether `stop` ended the wait. Printing can fail when the terminal
/// is gone. The changes matter more.
async fn finish_writes(
    app: &mut App,
    events: &mut mpsc::Receiver<AppEvent>,
    out: &mut impl io::Write,
    results: &mut Vec<(ToastLevel, String)>,
    stop: impl Future<Output = ()>,
) -> bool {
    let settle = |app: &mut App, event: AppEvent| {
        if matches!(&event, AppEvent::Data(data) if data.is_write_result()) {
            app.on_event(event);
        }
    };
    let mut announced = false;
    tokio::pin!(stop);
    loop {
        while let Ok(event) = events.try_recv() {
            settle(app, event);
        }
        for (level, text) in app.take_unread_results() {
            let _ = writeln!(out, "kite: {text}");
            results.push((level, text));
        }
        if !app.has_writes_in_flight() {
            return false;
        }
        if !announced {
            announced = true;
            let _ = writeln!(
                out,
                "kite: waiting for Kite to answer your last change; press Ctrl-C to stop waiting"
            );
        }
        tokio::select! {
            Some(event) = events.recv() => settle(app, event),
            () = &mut stop => {
                let _ = writeln!(
                    out,
                    "kite: stopped waiting, so the outcome of your last change is unknown; check your orders, GTTs, alerts, positions and watchlists"
                );
                return true;
            }
        }
    }
}

fn spawn_session_tasks(
    client: KiteConnect,
    ticker_url: url::Url,
    events_tx: mpsc::Sender<AppEvent>,
    app: &mut App,
    settings: &settings::Settings,
) -> Result<Vec<tokio::task::JoinHandle<()>>> {
    let movers_task = app.ensure_movers();

    let marketwatch_tasks = app.start_marketwatch();

    let (ticker, ticker_events) = client.ticker().url(ticker_url).spawn()?;
    ticker.set_subscriptions(
        app.desired_subscriptions()
            .into_iter()
            .map(|(token, mode)| (token, mode.into()))
            .collect(),
    )?;
    app.ticker = Some(ticker);
    let mut tasks: Vec<tokio::task::JoinHandle<()>> = vec![
        event::forward_ws_events(ticker_events, events_tx.clone()),
        event::spawn_terminal_events(events_tx.clone()),
        event::spawn_timer(events_tx.clone()),
        event::spawn_shutdown_events(events_tx.clone())?,
    ];
    tasks.extend(movers_task);
    tasks.extend(marketwatch_tasks);
    tasks.extend(data::spawn_pollers(
        client.clone(),
        events_tx.clone(),
        settings.poll_intervals(),
        app.alert_fetch_requests.clone(),
    ));
    app.load_shown_bids();
    tasks.push(data::spawn_refresh_profile(client, events_tx.clone()));
    if settings.update_check.unwrap_or(true) && !update::disabled_by_env() {
        tasks.push(update::spawn_check(events_tx));
    }

    Ok(tasks)
}

/// Whether to log in before the session starts. This makes no request, so a slow
/// connection cannot delay the first frame. A saved session that Kite rejects
/// ends with [`SessionExit::Relogin`] on the first reply.
fn startup_login_reason(rt: &Runtime) -> Option<LoginReason> {
    if !matches!(rt.resolve_credentials(), Ok(credentials) if credentials.access_token.is_some()) {
        return Some(LoginReason::FirstRun);
    }
    if !io::stdin().is_terminal() {
        return None;
    }
    rt.client().is_err().then_some(LoginReason::FirstRun)
}

async fn event_loop<B: ratatui::backend::Backend>(
    terminal: &mut Terminal<B>,
    app: &mut App,
    events: &mut mpsc::Receiver<AppEvent>,
) -> Result<SessionExit>
where
    B::Error: Send + Sync + 'static,
{
    let exit = drive(terminal, app, events).await;
    app.commit_open_editor();
    exit
}

async fn drive<B: ratatui::backend::Backend>(
    terminal: &mut Terminal<B>,
    app: &mut App,
    events: &mut mpsc::Receiver<AppEvent>,
) -> Result<SessionExit>
where
    B::Error: Send + Sync + 'static,
{
    loop {
        terminal.draw(|frame| ui::draw(frame, app))?;
        app.frame_shown();

        let mut event = loop {
            match events.recv().await {
                Some(AppEvent::Mouse(mouse, _)) if app.is_idle_move(mouse) => {}
                Some(event) => break event,
                None => return Ok(SessionExit::Quit),
            }
        };
        loop {
            app.on_event(event);
            // Before the next event, which could be a key that sends an order.
            if let Some(exit) = session_exit(app) {
                return Ok(exit);
            }
            let Ok(next) = events.try_recv() else { break };
            event = next;
        }
    }
}

fn session_exit(app: &App) -> Option<SessionExit> {
    if app.should_quit {
        return Some(SessionExit::Quit);
    }
    if app.should_logout {
        return Some(SessionExit::Logout);
    }
    if app.ws_fatal.as_deref() == Some(app::SESSION_EXPIRED) {
        return Some(SessionExit::Relogin);
    }
    app.session_change.map(|change| match change {
        SessionChange::SignedOut => SessionExit::SignedOut,
        SessionChange::Replaced => SessionExit::Restart,
    })
}

pub(crate) fn setup_terminal() -> Result<Terminal<ratatui::backend::CrosstermBackend<io::Stdout>>> {
    static PANIC_HOOK: std::sync::Once = std::sync::Once::new();
    enable_raw_mode().context("failed to enable raw terminal mode")?;
    let mut stdout = io::stdout();
    if let Err(error) = execute!(
        stdout,
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableBracketedPaste
    ) {
        restore_terminal_modes();
        return Err(error.into());
    }

    PANIC_HOOK.call_once(|| {
        let original_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal_modes();
            original_hook(info);
        }));
    });

    let backend = ratatui::backend::CrosstermBackend::new(stdout);
    match Terminal::new(backend) {
        Ok(terminal) => Ok(terminal),
        Err(error) => {
            restore_terminal_modes();
            Err(error.into())
        }
    }
}

fn restore_terminal_modes() {
    leave_screen(&mut io::stdout());
    // Last, because on Windows the end of mouse capture restores the console
    // mode from when it began, which was raw. Ctrl-C would then do nothing.
    let _ = disable_raw_mode();
}

fn leave_screen(out: &mut impl io::Write) {
    let _ = execute!(out, DisableMouseCapture);
    let _ = execute!(out, DisableBracketedPaste);
    // GNU screen and others can ignore the alternate screen, leaving the last frame behind.
    let _ = execute!(out, Clear(ClearType::All), MoveTo(0, 0));
    let _ = execute!(out, LeaveAlternateScreen);
}

pub(crate) fn restore_terminal(
    terminal: &mut Terminal<ratatui::backend::CrosstermBackend<io::Stdout>>,
) {
    restore_terminal_modes();
    let _ = terminal.show_cursor();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::{Modal, Side};
    use crate::tui::notes;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use kiteconnect::{CloseReason, TickerEvent};
    use ratatui::backend::TestBackend;
    use std::path::{Path, PathBuf};

    fn session(
        name: &str,
    ) -> (
        App,
        Terminal<TestBackend>,
        mpsc::Sender<AppEvent>,
        mpsc::Receiver<AppEvent>,
        PathBuf,
    ) {
        let dir = std::env::temp_dir().join(format!("kite-loop-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let path = dir.join("notes.json");

        let client = kiteconnect::KiteConnect::builder("test-key")
            .access_token(kiteconnect::AccessToken::new("tok").unwrap())
            .build()
            .expect("dummy client builds");
        let (events_tx, events_rx) = mpsc::channel(64);
        let mut app = App::new(
            client,
            events_tx.clone(),
            marketwatch::State::remote(None, String::new(), None),
            Pad::default(),
            false,
            &crate::tui::settings::Settings::default(),
        );
        app.notes_path = Some(path.clone());
        let terminal = Terminal::new(TestBackend::new(100, 30)).expect("test terminal");
        (app, terminal, events_tx, events_rx, path)
    }

    fn key(events_tx: &mpsc::Sender<AppEvent>, code: KeyCode, mods: KeyModifiers) {
        events_tx
            .try_send(AppEvent::key(KeyEvent::new(code, mods)))
            .expect("channel has room");
    }

    #[tokio::test]
    async fn a_pointer_move_that_changes_nothing_draws_no_frame() {
        let (mut app, mut terminal, _held, _unused, _path) = session("idle-moves");
        // One slot, so the loop finds an empty queue after each event, as with a real pointer.
        let (events_tx, mut events_rx) = mpsc::channel(1);
        tokio::spawn(async move {
            for column in 0..50 {
                let _ = events_tx
                    .send(AppEvent::mouse(crossterm::event::MouseEvent {
                        kind: crossterm::event::MouseEventKind::Moved,
                        column,
                        row: 0,
                        modifiers: KeyModifiers::NONE,
                    }))
                    .await;
            }
            let _ = events_tx.send(AppEvent::Timer).await;
            let _ = events_tx.send(AppEvent::Shutdown).await;
        });

        drive(&mut terminal, &mut app, &mut events_rx)
            .await
            .expect("the loop ends");

        let mut drawn = 0;
        terminal
            .draw(|frame| drawn = frame.count())
            .expect("a frame");
        assert_eq!(drawn, 2, "the first frame and the timer's");
    }

    fn type_into_a_new_note(events_tx: &mpsc::Sender<AppEvent>, text: &str) {
        key(events_tx, KeyCode::Char('n'), KeyModifiers::NONE); // open the pad
        key(events_tx, KeyCode::Char('n'), KeyModifiers::NONE); // start a draft
        for ch in text.chars() {
            key(events_tx, KeyCode::Char(ch), KeyModifiers::NONE);
        }
    }

    fn saved_bodies(path: &Path) -> Vec<String> {
        notes::load_from(path)
            .newest_first()
            .iter()
            .map(|note| note.body.clone())
            .collect()
    }

    #[cfg(unix)]
    #[test]
    fn leaving_clears_the_last_frame_before_the_alternate_screen() {
        let mut out = Vec::new();
        leave_screen(&mut out);
        assert!(
            String::from_utf8(out)
                .unwrap()
                .ends_with("\x1b[2J\x1b[1;1H\x1b[?1049l")
        );
    }

    #[tokio::test]
    async fn ctrl_c_saves_an_open_note_editor() {
        let (mut app, mut terminal, events_tx, mut events_rx, path) = session("ctrlc");
        type_into_a_new_note(&events_tx, "1520 is the level");
        key(&events_tx, KeyCode::Char('c'), KeyModifiers::CONTROL);

        let exit = event_loop(&mut terminal, &mut app, &mut events_rx)
            .await
            .expect("loop ends cleanly");
        assert!(matches!(exit, SessionExit::Quit));
        assert_eq!(
            saved_bodies(&path),
            vec!["1520 is the level".to_string()],
            "Ctrl-C threw away the open editor's text"
        );
    }

    #[tokio::test]
    async fn q_flushes_a_pad_with_unsaved_changes() {
        let (mut app, mut terminal, events_tx, mut events_rx, path) = session("quit-key");
        app.notes.upsert(None, "unflushed thought", None, 1_000);
        key(&events_tx, KeyCode::Char('q'), KeyModifiers::NONE);

        let exit = event_loop(&mut terminal, &mut app, &mut events_rx)
            .await
            .expect("loop ends cleanly");
        assert!(matches!(exit, SessionExit::Quit));
        assert_eq!(saved_bodies(&path), vec!["unflushed thought".to_string()]);
    }

    #[tokio::test]
    async fn a_relogin_teardown_saves_an_open_note_editor() {
        let (mut app, mut terminal, events_tx, mut events_rx, path) = session("relogin");
        type_into_a_new_note(&events_tx, "thesis for the swing");
        events_tx
            .try_send(AppEvent::Data(data::DataEvent::Orders(Err(
                "kite API error TokenException (HTTP 403): Invalid session".to_string(),
            ))))
            .expect("channel has room");

        let exit = event_loop(&mut terminal, &mut app, &mut events_rx)
            .await
            .expect("loop ends cleanly");
        assert!(
            matches!(exit, SessionExit::Relogin),
            "an expired token must end the session for re-login"
        );
        assert_eq!(
            saved_bodies(&path),
            vec!["thesis for the swing".to_string()],
            "a relogin teardown threw away the open editor's text"
        );
    }

    #[tokio::test]
    async fn queued_enters_cannot_send_an_order_whose_review_was_never_drawn() {
        let (mut app, mut terminal, events_tx, mut events_rx, _) = session("confirm");
        app.list_contracts_for_test(&[("NSE", "INFY", 1)]);
        app.open_ticket(Side::Buy, "NSE".into(), "INFY".into(), 1, 0, None);
        let Some(Modal::Ticket(ticket)) = app.modals.last_mut() else {
            panic!("a ticket opens");
        };
        ticket.qty = "10".to_string();
        ticket.price = "100".to_string();
        ticket.order_type = kiteconnect::OrderType::Limit;
        key(&events_tx, KeyCode::Enter, KeyModifiers::NONE);
        key(&events_tx, KeyCode::Enter, KeyModifiers::NONE);
        key(&events_tx, KeyCode::Char('c'), KeyModifiers::CONTROL);

        drive(&mut terminal, &mut app, &mut events_rx)
            .await
            .expect("loop ends cleanly");
        assert!(
            matches!(app.modals.last(), Some(Modal::Confirm(_))),
            "the review is still open"
        );
        assert!(!app.pending_action, "the order was sent before its review");

        app.should_quit = false;
        key(&events_tx, KeyCode::Char('y'), KeyModifiers::NONE);
        key(&events_tx, KeyCode::Char('c'), KeyModifiers::CONTROL);
        drive(&mut terminal, &mut app, &mut events_rx)
            .await
            .expect("loop ends cleanly");
        assert!(app.pending_action, "y on a drawn review sends it");
        assert!(app.modals.is_empty());
    }

    #[tokio::test]
    async fn a_key_behind_the_end_of_the_session_sends_nothing() {
        for (name, end) in [
            ("quit", AppEvent::Shutdown),
            ("replaced", AppEvent::Session(SessionChange::Replaced)),
            ("signed-out", AppEvent::Session(SessionChange::SignedOut)),
        ] {
            let (mut app, mut terminal, events_tx, mut events_rx, _) = session(name);
            app.list_contracts_for_test(&[("NSE", "INFY", 1)]);
            app.open_ticket(Side::Buy, "NSE".into(), "INFY".into(), 1, 0, None);
            let Some(Modal::Ticket(ticket)) = app.modals.last_mut() else {
                panic!("a ticket opens");
            };
            ticket.qty = "10".to_string();
            ticket.price = "100".to_string();
            ticket.order_type = kiteconnect::OrderType::Limit;
            app.on_event(AppEvent::key(KeyEvent::new(
                KeyCode::Enter,
                KeyModifiers::NONE,
            )));
            assert!(matches!(app.modals.last(), Some(Modal::Confirm(_))));
            events_tx.try_send(end).expect("channel has room");
            key(&events_tx, KeyCode::Char('y'), KeyModifiers::NONE);

            drive(&mut terminal, &mut app, &mut events_rx)
                .await
                .expect("loop ends cleanly");
            assert!(!app.pending_action, "{name}: sent");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_amo_review_counts_its_time_from_when_the_terminal_has_the_frame() {
        let (mut app, mut terminal, events_tx, mut events_rx, _) = session("amo-shown");
        app.list_contracts_for_test(&[("NSE", "INFY", 1)]);
        app.open_ticket(Side::Buy, "NSE".into(), "INFY".into(), 1, 0, None);
        let Some(Modal::Ticket(ticket)) = app.modals.last_mut() else {
            panic!("a ticket opens");
        };
        ticket.qty = "10".to_string();
        ticket.price = "100".to_string();
        ticket.order_type = kiteconnect::OrderType::Limit;
        app.on_event(AppEvent::key(KeyEvent::new(
            KeyCode::Enter,
            KeyModifiers::NONE,
        )));
        let Some(Modal::Confirm(review)) = app.modals.last() else {
            panic!("a review opens");
        };
        review.viewport.opened_by_itself();
        // The frame is built, and the terminal takes 3 seconds to accept it.
        terminal
            .draw(|frame| ui::draw(frame, &app))
            .expect("a frame");
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        key(&events_tx, KeyCode::Char('y'), KeyModifiers::NONE);
        key(&events_tx, KeyCode::Char('c'), KeyModifiers::CONTROL);
        drive(&mut terminal, &mut app, &mut events_rx)
            .await
            .expect("loop ends cleanly");
        assert!(!app.pending_action);
    }

    /// Confirms a cancel of five orders and quits before the next frame. Gives
    /// the app, its events, and the mock that counts the cancels.
    async fn quit_after_confirming_five_cancels<'a>(
        server: &'a httpmock::MockServer,
        name: &str,
    ) -> (App, mpsc::Receiver<AppEvent>, httpmock::Mock<'a>) {
        use crate::tui::data::CancelOrderTarget;
        use crate::tui::ticket::{ConfirmState, PendingAction};
        let cancels = server
            .mock_async(|when, then| {
                when.method(httpmock::Method::DELETE);
                then.status(200)
                    .json_body(serde_json::json!({"status": "success", "data": {"order_id": "1"}}));
            })
            .await;
        let (_, mut terminal, events_tx, mut events_rx, path) = session(name);
        let client = KiteConnect::builder("test-key")
            .access_token(kiteconnect::AccessToken::new("tok").unwrap())
            .base_url(server.base_url())
            .build()
            .unwrap();
        let mut app = App::new(
            client,
            events_tx.clone(),
            marketwatch::State::remote(None, String::new(), None),
            Pad::default(),
            false,
            &crate::tui::settings::Settings::default(),
        );
        app.notes_path = Some(path);
        let targets = (1..=5)
            .map(|id| CancelOrderTarget {
                parent_order_id: None,
                variety: "regular".into(),
                order_id: id.to_string(),
            })
            .collect();
        app.modals.push(Modal::Confirm(Box::new(ConfirmState::plain(
            "Cancel 5 orders".into(),
            vec![("Orders".into(), "5".into())],
            PendingAction::CancelOrders { targets },
        ))));
        key(&events_tx, KeyCode::Char('y'), KeyModifiers::NONE);
        key(&events_tx, KeyCode::Char('q'), KeyModifiers::NONE);
        let exit = event_loop(&mut terminal, &mut app, &mut events_rx)
            .await
            .expect("loop ends cleanly");
        assert!(matches!(exit, SessionExit::Quit));
        (app, events_rx, cancels)
    }

    async fn finish(
        app: &mut App,
        events: &mut mpsc::Receiver<AppEvent>,
        stop: impl Future<Output = ()>,
    ) -> (bool, String, Vec<(ToastLevel, String)>) {
        let (mut out, mut results) = (Vec::new(), Vec::new());
        let stopped = finish_writes(app, events, &mut out, &mut results, stop).await;
        (stopped, String::from_utf8(out).unwrap(), results)
    }

    #[tokio::test]
    async fn quitting_sends_the_rest_of_a_confirmed_batch_and_prints_the_result() {
        let server = httpmock::MockServer::start_async().await;
        let (mut app, mut events, cancels) =
            quit_after_confirming_five_cancels(&server, "finish-batch").await;

        let (stopped, out, results) =
            finish(&mut app, &mut events, std::future::pending::<()>()).await;

        cancels.assert_calls_async(5).await;
        assert!(!stopped);
        assert_eq!(
            out,
            "kite: waiting for Kite to answer your last change; press Ctrl-C to stop waiting\n\
             kite: 5 orders cancelled: 1, 2, 3, 4, 5\n"
        );
        assert_eq!(
            results,
            [(
                ToastLevel::Success,
                "5 orders cancelled: 1, 2, 3, 4, 5".to_string()
            )],
            "the next session shows it again"
        );
    }

    #[tokio::test]
    async fn a_result_that_arrives_just_before_quitting_is_printed() {
        use crate::tui::data::{DataEvent, OrderReply};
        let (mut app, mut terminal, events_tx, mut events, _) = session("result-then-quit");
        for event in [
            DataEvent::OrderPlaced(Ok(OrderReply {
                order_id: "151220000000000".into(),
                slice_problems: None,
            })),
            DataEvent::Orders(Err("offline".into())),
        ] {
            events_tx.try_send(AppEvent::Data(event)).unwrap();
        }
        key(&events_tx, KeyCode::Char('q'), KeyModifiers::NONE);
        event_loop(&mut terminal, &mut app, &mut events)
            .await
            .expect("loop ends cleanly");

        let (_, out, _) = finish(&mut app, &mut events, std::future::pending::<()>()).await;
        assert_eq!(out, "kite: order placed: 151220000000000\n");
    }

    #[tokio::test]
    async fn stopping_the_wait_says_the_outcome_is_unknown() {
        let server = httpmock::MockServer::start_async().await;
        let (mut app, mut events, _) =
            quit_after_confirming_five_cancels(&server, "stop-waiting").await;

        let (stopped, out, _) = finish(&mut app, &mut events, std::future::ready(())).await;
        assert!(stopped);
        assert!(
            out.ends_with("the outcome of your last change is unknown; check your orders, GTTs, alerts, positions and watchlists\n"),
            "{out}"
        );
    }

    #[tokio::test]
    async fn quitting_with_nothing_in_flight_prints_nothing() {
        use crate::tui::data::DataEvent;
        let (mut app, _, events_tx, mut events, _) = session("nothing-in-flight");
        events_tx
            .try_send(AppEvent::Data(DataEvent::Orders(Err("offline".into()))))
            .unwrap();

        let (_, out, _) = finish(&mut app, &mut events, std::future::pending::<()>()).await;
        assert_eq!(out, "");
    }

    #[tokio::test]
    async fn an_unsupported_ticker_auth_method_keeps_the_rest_session_open() {
        let (mut app, mut terminal, events_tx, mut events_rx, path) = session("ws-method");
        events_tx
            .try_send(AppEvent::Ws(TickerEvent::Closed(
                CloseReason::HandshakeRejected(
                    "Invalid auth token; check ticker authentication settings".into(),
                ),
            )))
            .unwrap();
        key(&events_tx, KeyCode::Char('q'), KeyModifiers::NONE);
        let exit = event_loop(&mut terminal, &mut app, &mut events_rx)
            .await
            .unwrap();
        assert!(matches!(exit, SessionExit::Quit));
        assert_ne!(app.ws_fatal.as_deref(), Some(app::SESSION_EXPIRED));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn a_saved_session_change_ends_the_tui_session() {
        for (change, name) in [
            (SessionChange::SignedOut, "signed-out"),
            (SessionChange::Replaced, "replaced"),
        ] {
            let (mut app, mut terminal, events_tx, mut events_rx, path) = session(name);
            events_tx.try_send(AppEvent::Session(change)).unwrap();
            let exit = event_loop(&mut terminal, &mut app, &mut events_rx)
                .await
                .unwrap();
            match change {
                SessionChange::SignedOut => assert!(matches!(exit, SessionExit::SignedOut)),
                SessionChange::Replaced => assert!(matches!(exit, SessionExit::Restart)),
            }
            std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        }
    }

    #[tokio::test]
    async fn a_ticker_auth_rejection_ends_the_session_for_recovery() {
        let (mut app, mut terminal, events_tx, mut events_rx, path) = session("ws-auth");
        events_tx
            .try_send(AppEvent::Ws(TickerEvent::Closed(
                CloseReason::AuthRejected("WebSocket auth rejected (HTTP 403)".into()),
            )))
            .unwrap();
        let exit = event_loop(&mut terminal, &mut app, &mut events_rx)
            .await
            .unwrap();
        assert!(matches!(exit, SessionExit::Relogin));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn a_ticker_closed_for_good_stays_fatal_without_restarting() {
        for (name, reason) in [
            (
                "ws-refusal",
                CloseReason::HandshakeRejected(
                    "WebSocket handshake refused (HTTP 403); blocked by proxy".into(),
                ),
            ),
            ("ws-limit", CloseReason::SubscriptionLimit),
            ("ws-requested", CloseReason::Requested),
        ] {
            let expected = reason.to_string();
            let (mut app, mut terminal, events_tx, mut events_rx, path) = session(name);
            let sender = tokio::spawn(async move {
                events_tx
                    .send(AppEvent::Ws(TickerEvent::Closed(reason)))
                    .await
                    .unwrap();
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                key(&events_tx, KeyCode::Char('c'), KeyModifiers::CONTROL);
            });
            let exit = event_loop(&mut terminal, &mut app, &mut events_rx)
                .await
                .unwrap();
            assert!(matches!(exit, SessionExit::Quit), "{name}");
            assert_eq!(app.ws_fatal.as_deref(), Some(expected.as_str()), "{name}");
            assert_eq!(app.ws_state, crate::tui::event::WsState::Closed, "{name}");
            assert!(
                app.toasts().iter().any(|toast| toast.text == expected),
                "{name}"
            );
            sender.await.unwrap();
            std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        }
    }

    #[tokio::test]
    async fn an_expired_fetch_ends_the_session_for_login() {
        use crate::tui::data::DataEvent;
        let (mut app, mut terminal, events_tx, mut events_rx, notes) = session("expired");
        events_tx
            .try_send(AppEvent::Data(DataEvent::Orders(Err(
                "orders: kite API error TokenException (HTTP 403): expired".into(),
            ))))
            .unwrap();
        let exit = event_loop(&mut terminal, &mut app, &mut events_rx)
            .await
            .unwrap();
        assert!(matches!(exit, SessionExit::Relogin));
        std::fs::remove_dir_all(notes.parent().unwrap()).unwrap();
    }
}
