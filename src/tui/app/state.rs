use super::charts::now_epoch;
use super::recent_writes::RecentWrites;
use super::{App, InstrumentReload, marketwatch};
use crate::tui::alerts;
use crate::tui::bids;
use crate::tui::candles::{CandleRequests, CandleStore};
use crate::tui::data::{self, ChartInterval};
use crate::tui::event::AppEvent;
use crate::tui::event::WsState;
use crate::tui::form::FormViewport;
use crate::tui::notes::Pad;
use crate::tui::pane_state::{self, ChartBinding, ChartId, ChartPane};
use crate::tui::price_trail::PriceTrails;
use crate::tui::settings::{self, Settings};
use crate::tui::ui;
use crate::tui::workspace::{PaneId, Preset, Workspaces};
use kiteconnect::KiteConnect;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Instant;
use tokio::sync::mpsc;

impl App {
    #[expect(
        clippy::too_many_lines,
        reason = "constructor initializes independent session fields together"
    )]
    pub fn new(
        client: KiteConnect,
        events_tx: mpsc::Sender<AppEvent>,
        watch: marketwatch::State,
        notes: Pad,
        ephemeral: bool,
        settings: &Settings,
    ) -> Self {
        let watch_pane = pane_state::WatchPane::opened(watch.remembered().cloned());

        let account = watch.account().to_string();
        let remembered = settings.workspace_preferences(&account);
        let mut workspaces = Workspaces::default();
        workspaces.load(settings.custom_workspaces());
        let workspace = remembered
            .active
            .filter(|id| workspaces.exists(*id))
            .unwrap_or(Preset::Overview.into());
        for id in workspaces.ids() {
            let focused = remembered
                .focused
                .iter()
                .find(|(saved, _)| *saved == id)
                .map(|(_, pane)| *pane);
            let maximized = remembered
                .maximized
                .iter()
                .find(|(saved, _)| *saved == id)
                .map(|(_, pane)| *pane);
            workspaces.restore(id, focused, maximized);
        }
        let (interval, volume, indicator) = (
            settings.chart_interval().unwrap_or(ChartInterval::M5),
            settings.chart_volume.unwrap_or(true),
            settings.chart_indicator().unwrap_or_default(),
        );
        let chart =
            |id, binding| ChartPane::new(ChartId::new(id), binding, interval, volume, indicator);
        Self {
            workspace,
            workspaces,
            account,
            chart_panel: None,
            should_quit: false,
            should_logout: false,
            session_change: None,
            exit_notice: None,
            ws_state: WsState::Connecting,
            ws_fatal: None,
            started_at: Instant::now(),
            ticks: HashMap::new(),
            stale_ltps: HashSet::new(),
            price_only: HashSet::new(),
            weekend_trades: HashMap::new(),
            ticker_lost_at: None,
            polled_at: HashMap::new(),
            flash: HashMap::new(),
            price_trails: PriceTrails::default(),
            watch,
            notes,
            #[cfg(test)]
            notes_path: None,
            ephemeral,
            alerts: None,
            alert_history: None,
            alert_index: alerts::AlertIndex::default(),
            movers: None,
            movers_preset: settings.movers_preset.clone(),
            movers_universe: settings.movers_universe().unwrap_or_default(),
            chart_maximized: false,
            movers_load: super::movers::MoversLoad::default(),
            screener_presets: Vec::new(),
            movers_failed: None,
            positions: None,
            positions_grouping: settings.positions_grouping(),
            position_groups: crate::positions::PositionGroups::default(),
            positions_groups_collapsed: false,
            holdings: None,
            holdings_mtf: false,
            holdings_error: None,
            auctions: None,
            bids: bids::State::default(),
            mf_holdings: None,
            orders: None,
            gtts: None,
            gtt_tokens: HashMap::new(),
            margin_available: None,
            update_available: None,
            funds: None,
            funds_read_at: None,
            funds_failed: false,
            profile: None,
            profile_failed: false,
            instruments: None,
            instruments_stand_in: false,
            instruments_error: None,
            instrument_reload: InstrumentReload::started(now_epoch()),
            chart_pane: chart(0, ChartBinding::SelectionOf(PaneId::OrdersBook)),
            default_product: settings.default_product_index(),
            candles: CandleStore::default(),
            circuits: HashMap::new(),
            circuits_old: HashSet::new(),
            circuits_aged_at: Instant::now(),
            circuits_inflight: HashSet::new(),
            circuits_at: None,
            circuit_failures: 0,
            candle_requests: CandleRequests::default(),
            recent_legs: Vec::new(),
            leg_visible: false,
            splits: settings.split_ratios(),
            drag_split: None,
            #[cfg(test)]
            settings_path: None,
            workspace_body: Cell::default(),
            help_max_scroll: Cell::new(0),
            modals: Vec::new(),
            pending_action: false,
            writes_in_flight: 0,
            toast_source: super::notifications::ToastSource::Input,
            preview_seq: 0,
            placed_ticket: None,
            alert_request_seq: 0,
            order_history_seq: 0,
            last_postback_refresh: None,
            confirm_presses: super::confirm_press::ConfirmPresses::default(),
            postback_refresh_due: false,
            postback_holdings_due: false,
            books_asked_at: HashMap::new(),
            hit: RefCell::new(ui::HitMap::default()),
            books: pane_state::Books::default(),
            watch_pane,
            watch_cycled: None,
            watch_read_due: None,
            bids_pane: pane_state::BidsPane::default(),
            trading_chart: chart(1, ChartBinding::SelectionOf(PaneId::TradingWatch)),
            derivatives_chain: {
                let mut chain = pane_state::ChainPane::default();
                chain.set_strike_order(settings.option_strike_order());
                chain
            },
            option_oi_lots: settings.option_oi_lots.unwrap_or(false),
            privacy: settings.privacy.unwrap_or(false),
            derivatives_chart: chart(2, ChartBinding::UnderlyingOf(PaneId::DerivativesChain)),
            derivatives_leg: chart(3, ChartBinding::SelectionOf(PaneId::DerivativesChain)),
            funds_view: FormViewport::default(),
            indices_view: FormViewport::default(),
            movers_view: FormViewport::default(),
            positions_gen: 0,
            orders_gen: 0,
            holdings_gen: 0,
            mf_gen: 0,
            gtts_gen: 0,
            alerts_gen: 0,
            alert_fetch_requests: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            alerts_applied: data::AlertListSequence::default(),
            alert_writes: RecentWrites::default(),
            gtt_writes: RecentWrites::default(),
            order_writes: RecentWrites::default(),
            toasts: VecDeque::new(),
            error_toasts: HashMap::new(),
            client,
            events_tx,
            ticker: None,
            uuid: String::new(),
            last_subs: HashMap::new(),
            ticket_prefs: HashMap::new(),
            remember_fno_quantity: settings.remember_fno_quantity.unwrap_or(false),
            fno_quantities: HashMap::new(),
        }
    }

    #[cfg_attr(
        not(test),
        expect(
            clippy::unused_self,
            reason = "test builds use the per-app settings path"
        )
    )]
    pub(in crate::tui::app) fn settings_file(&self) -> Option<std::path::PathBuf> {
        #[cfg(test)]
        {
            self.settings_path.clone()
        }
        #[cfg(not(test))]
        {
            settings::config_file_path()
        }
    }
}

#[cfg(test)]
mod workspace_persistence_tests {

    use super::super::test_support::char_key;
    use super::super::{KeyCode, KeyEvent, KeyModifiers};
    use super::{App, AppEvent, Pad, settings};
    use crate::tui::KiteConnect;
    use crate::tui::marketwatch::State as WatchState;
    use crate::tui::settings::Settings;
    use crate::tui::workspace::{PaneId, Preset};
    use std::path::PathBuf;

    use tokio::sync::mpsc;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("kite-workspaces-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir.join("tui.json")
    }

    fn app_for(account: &str, settings: &Settings) -> App {
        let client = KiteConnect::builder("test-key")
            .access_token(kiteconnect::AccessToken::new("tok").unwrap())
            .build()
            .expect("dummy client builds");
        let (events_tx, _events_rx) = mpsc::channel::<AppEvent>(8);
        App::new(
            client,
            events_tx,
            WatchState::remote(None, account.to_string(), None),
            Pad::default(),
            false,
            settings,
        )
    }

    #[test]
    fn startup_opens_the_remembered_workspace_focus_and_maximize() {
        let settings = settings::from_json(
            r#"{"workspaces":{"version":2,"accounts":{"AB1234":{
                "active":"trading",
                "focused":{"trading":"trading.orders","portfolio":"portfolio.funds"},
                "maximized":{"trading":"trading.orders"}
            }}}}"#,
        );
        let app = app_for("AB1234", &settings);
        assert_eq!(app.workspace(), Preset::Trading);
        assert_eq!(app.focused_pane(), PaneId::TradingOrders);
        assert_eq!(
            app.workspaces.maximized(Preset::Trading),
            Some(PaneId::TradingOrders)
        );
        assert_eq!(
            app.workspaces.focused(Preset::Portfolio),
            PaneId::PortfolioFunds,
            "a workspace not on screen still restores its own focus"
        );
        assert_eq!(app.workspaces.maximized(Preset::Portfolio), None);
    }

    #[test]
    fn a_remembered_single_view_opens_the_workspace_that_holds_it() {
        let settings = settings::from_json(
            r#"{"workspaces":{"version":1,"accounts":{"AB1234":{"active":"alerts"}}}}"#,
        );
        let app = app_for("AB1234", &settings);
        assert_eq!(app.workspace(), Preset::Orders);
        assert_eq!(app.focused_pane(), PaneId::OrdersAlerts);
        assert_eq!(app.workspaces.maximized(Preset::Orders), None);
    }

    #[test]
    fn a_stale_remembered_workspace_falls_back_to_overview_without_writing() {
        let path = scratch("stale");
        let original = r#"{"workspaces":{"version":2,"accounts":{"AB1234":{"active":"atlantis","focused":{"overview":"trading.watch"}}}}}"#;
        std::fs::write(&path, original).expect("write");

        let settings = settings::from_json(original);
        let app = app_for("AB1234", &settings);
        assert_eq!(app.workspace(), Preset::Overview);
        assert_eq!(
            app.focused_pane(),
            PaneId::OverviewPositions,
            "a pane the Overview does not draw is not its focus"
        );
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            original,
            "startup corrects nothing on disk"
        );
    }

    #[test]
    fn one_account_neither_reads_nor_overwrites_anothers_workspace() {
        let path = scratch("accounts");
        std::fs::write(
            &path,
            r#"{"workspaces":{"version":2,"accounts":{"CD5678":{"active":"derivatives"}}}}"#,
        )
        .expect("write");
        let settings = settings::from_json(&std::fs::read_to_string(&path).expect("read"));

        let mut app = app_for("AB1234", &settings);
        assert_eq!(
            app.workspace(),
            Preset::Overview,
            "AB1234 has no entry of its own"
        );
        app.settings_path = Some(path.clone());
        app.on_key(char_key('3'));

        let saved = settings::from_json(&std::fs::read_to_string(&path).expect("read"));
        assert_eq!(
            saved.workspace_preferences("AB1234").active,
            Some(Preset::Portfolio.into())
        );
        assert_eq!(
            saved.workspace_preferences("CD5678").active,
            Some(Preset::Derivatives.into()),
            "the other account's workspace is untouched"
        );
    }

    #[test]
    fn an_ephemeral_session_saves_no_workspace() {
        let path = scratch("ephemeral");
        std::fs::write(&path, "{}").expect("write");
        let settings = Settings::default();
        let mut app = app_for("", &settings);
        app.settings_path = Some(path.clone());

        app.on_key(char_key('3'));
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "{}");
    }

    #[tokio::test]
    async fn a_restart_lands_on_the_workspace_focus_zoom_and_seam_the_session_left() {
        use crate::tui::marketwatch::WatchItem;
        use crate::tui::split::Split;
        use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

        const W: u16 = 160;
        const H: u16 = 40;
        let render = |app: &App| {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(W, H)).expect("terminal");
            terminal
                .draw(|frame| crate::tui::ui::draw(frame, app))
                .expect("frame draws");
        };
        let mouse = |kind: MouseEventKind, column: u16, row: u16| MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };

        let path = scratch("round-trip");
        let mut app = app_for("AB1234", &Settings::default());
        app.settings_path = Some(path.clone());
        app.orders = Some(vec![super::super::test_support::sample_order("OPEN")]);
        app.set_watch_for_test(crate::tui::marketwatch::State::test_loaded(vec![
            WatchItem {
                exchange: "NSE".into(),
                tradingsymbol: "INFY".into(),
                instrument_token: 408_065,
                ..WatchItem::default()
            },
        ]));

        app.on_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert_eq!(app.workspace(), Preset::Trading);

        render(&app);
        let (strip, span) = {
            let hit = app.hit.borrow();
            hit.regions
                .iter()
                .find_map(|region| match region.action {
                    crate::tui::ui::HitAction::Divider { split, span }
                        if split == Split::TradingRoot.into() =>
                    {
                        Some((region.rect, span))
                    }
                    _ => None,
                })
                .expect("the seam recorded its divider")
        };
        let want = span.x + 49;
        app.on_mouse(mouse(
            MouseEventKind::Down(MouseButton::Left),
            strip.x,
            strip.y,
        ));
        app.on_mouse(mouse(MouseEventKind::Drag(MouseButton::Left), want, 10));
        app.on_mouse(mouse(MouseEventKind::Up(MouseButton::Left), want, 10));

        for _ in 0..3 {
            app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        }
        assert_eq!(app.focused_pane(), PaneId::TradingOrders);
        app.on_key(char_key('z'));
        assert_eq!(
            app.workspaces.maximized(Preset::Trading),
            Some(PaneId::TradingOrders)
        );

        let settings = settings::from_json(&std::fs::read_to_string(&path).expect("read"));
        let restarted = app_for("AB1234", &settings);
        assert_eq!(restarted.workspace(), Preset::Trading);
        assert_eq!(restarted.focused_pane(), PaneId::TradingOrders);
        assert_eq!(
            restarted.workspaces.maximized(Preset::Trading),
            Some(PaneId::TradingOrders)
        );
        assert_eq!(
            restarted.splits.get(Split::TradingRoot),
            app.splits.get(Split::TradingRoot),
            "the seam comes back where the drag left it"
        );
    }

    #[tokio::test]
    async fn navigation_writes_the_choice_and_selection_does_not() {
        let path = scratch("writes");
        let settings = Settings::default();
        let mut app = app_for("AB1234", &settings);
        app.settings_path = Some(path.clone());

        app.on_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert_eq!(app.workspace(), Preset::Trading);
        let saved = settings::from_json(&std::fs::read_to_string(&path).expect("read"));
        assert_eq!(
            saved.workspace_preferences("AB1234").active,
            Some(Preset::Trading.into())
        );

        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(app.focused_pane(), PaneId::TradingChart);
        let saved = settings::from_json(&std::fs::read_to_string(&path).expect("read"));
        assert_eq!(
            saved.workspace_preferences("AB1234").focused,
            vec![(Preset::Trading.into(), PaneId::TradingChart)]
        );

        let before = std::fs::read_to_string(&path).expect("read");
        app.on_key(char_key('j'));
        app.on_key(char_key('k'));
        assert_eq!(std::fs::read_to_string(&path).expect("read"), before);
    }

    #[tokio::test]
    async fn a_zoomed_pane_takes_the_focus_from_a_hidden_one() {
        let settings = settings::from_json(
            r#"{"custom_workspaces":{"7":{"name":"Desk","layout":
                {"split":"right","panes":["orders.orders","trading.watch"]}}},
              "workspaces":{"version":2,"accounts":{"AB1234":{"active":"7",
                "focused":{"7":"orders.orders"},"maximized":{"7":"trading.watch"}}}}}"#,
        );
        let mut app = app_for("AB1234", &settings);
        assert_eq!(app.workspaces.title(app.workspace()), "Desk");
        assert_eq!(app.focused_pane(), PaneId::TradingWatch);
        app.orders = Some(vec![super::super::test_support::sample_order("OPEN")]);
        super::super::test_support::screen(&app, 150, 40);
        app.on_key(char_key('x'));
        assert!(!matches!(
            app.modals.last(),
            Some(super::super::Modal::Confirm(_))
        ));
    }

    #[tokio::test]
    async fn a_new_workspace_on_a_reused_key_starts_unremembered() {
        use crate::tui::workspace::{Custom, Slot, Template, WorkspaceId};
        let path = scratch("reuse");
        let slot = Slot::ALL[0];
        let tree = Template::Simple.tree().expect("Simple has a layout");
        let first = Custom::new("Old".into(), tree.clone());
        settings::save_custom_workspace(&path, slot, &first).expect("save");
        let read = || settings::from_json(&std::fs::read_to_string(&path).expect("read"));
        let mut other = app_for("AB1234", &read());
        other.settings_path = Some(path.clone());
        other.on_key(char_key('7'));
        other.on_key(char_key('z'));

        let loaded = read().custom_workspaces().remove(0).1.expect("readable");
        settings::delete_custom_workspace(&path, slot, &loaded).expect("delete");
        let second = Custom::new("New".into(), tree);
        settings::save_custom_workspace(&path, slot, &second).expect("save");
        let app = app_for("AB1234", &read());
        assert_eq!(app.workspace(), Preset::Overview);
        assert_eq!(app.workspaces.maximized(WorkspaceId::Custom(slot)), None);
        std::fs::remove_dir_all(path.parent().expect("parent")).ok();
    }

    #[tokio::test]
    async fn a_restart_restores_independent_zoom_state_per_workspace() {
        let path = scratch("zoom-per-workspace");
        let mut app = app_for("AB1234", &Settings::default());
        app.settings_path = Some(path.clone());

        app.switch_workspace(Preset::Trading);
        app.focus_pane_for_test(PaneId::TradingOrders);
        app.on_key(char_key('z'));

        app.switch_workspace(Preset::Portfolio);
        assert_eq!(app.workspaces.maximized(Preset::Portfolio), None);
        app.focus_pane_for_test(PaneId::PortfolioHoldings);
        app.on_key(char_key('z'));

        app.switch_workspace(Preset::Trading);
        assert_eq!(
            app.workspaces.maximized(Preset::Trading),
            Some(PaneId::TradingOrders)
        );

        let saved = settings::from_json(&std::fs::read_to_string(&path).expect("read"));
        let restarted = app_for("AB1234", &saved);
        assert_eq!(restarted.workspace(), Preset::Trading);
        assert_eq!(
            restarted.workspaces.maximized(Preset::Trading),
            Some(PaneId::TradingOrders)
        );
        assert_eq!(
            restarted.workspaces.maximized(Preset::Portfolio),
            Some(PaneId::PortfolioHoldings)
        );
        std::fs::remove_dir_all(path.parent().expect("parent")).ok();
    }
}
