use super::super::{App, ExecItem, MenuAction, Modal, PaneId, SearchState, ToastLevel};
use crate::tui::instruments::Instrument;
use crate::tui::palette::Jump;
use crate::tui::settings;
use crate::tui::ticket::{ConfirmState, PendingAction};
use kiteconnect::OrderType;

impl App {
    pub(in crate::tui::app) fn exec_palette(&mut self, item: ExecItem) {
        match item {
            ExecItem::Quit => self.should_quit = true,
            ExecItem::Jump(Jump::Workspace(preset)) => self.switch_workspace(preset),
            ExecItem::Jump(Jump::Pane(pane)) => self.show_pane(pane),
            ExecItem::FocusPane(pane) => self.focus_or_zoom(pane),
            ExecItem::Watchlist(cmd) => self.exec_watchlist(cmd),
            ExecItem::Workspace(cmd) => self.exec_workspace(cmd),
            ExecItem::Pane { cmd, .. } => self.exec_pane(cmd),
            ExecItem::MoversPreset { key, .. } => self.select_movers_preset(key),
            ExecItem::Theme(name) => self.apply_theme(&name),
            ExecItem::Action(action) => self.exec_menu_action(action),
            ExecItem::Instrument(inst) => self.show_in_trading(&inst),
            ExecItem::Alert(inst) => self.open_alert_form(
                &inst.exchange,
                &inst.tradingsymbol,
                inst.instrument_token,
                &inst.segment,
            ),
            ExecItem::Order {
                side,
                instrument,
                qty,
                price,
            } => {
                if instrument.is_index() {
                    self.toast(ToastLevel::Error, "indices are not tradable");
                    return;
                }

                let token = instrument.instrument_token;
                self.open_ticket(
                    side,
                    instrument.exchange.clone(),
                    instrument.tradingsymbol.clone(),
                    token,
                    0,
                    None,
                );

                if let Some(Modal::Ticket(ticket)) = self.modals.last_mut() {
                    // Set here, not passed above: a caller's own quantity is not remembered.
                    if let Some(qty) = qty {
                        ticket.qty = qty.to_string().into();
                    }
                    if let Some(price) = price {
                        ticket.price = price.to_string().into();
                        ticket.order_type = OrderType::Limit;
                    }
                }
            }
        }
    }

    /// Selects an instrument in the Trading watchlist, added first if it is not there.
    pub(in crate::tui::app) fn show_in_trading(&mut self, inst: &Instrument) {
        self.select_or_add_watch(PaneId::TradingWatch, inst);
        self.show_pane(PaneId::TradingWatch);
        self.ensure_candles(true);
    }

    pub(in crate::tui::app) fn apply_theme(&mut self, name: &str) {
        let Some(theme) = settings::preset(name) else {
            let names: Vec<&str> = settings::preset_names().collect();
            self.toast(
                ToastLevel::Error,
                format!("unknown theme: {name} (try {})", names.join(", ")),
            );
            return;
        };

        let canonical = settings::preset_names()
            .find(|candidate| settings::preset(candidate) == Some(theme))
            .unwrap_or(name);
        settings::set_theme(theme);
        if let Some(path) = self.settings_file()
            && let Err(err) = settings::save_theme_preset(&path, canonical)
        {
            self.toast(
                ToastLevel::Error,
                format!("theme applied but not saved: {err}"),
            );
            return;
        }
        self.toast(ToastLevel::Success, format!("theme: {canonical}"));
    }

    pub(in crate::tui::app) fn exec_menu_action(&mut self, action: MenuAction) {
        match action {
            MenuAction::ToggleChart => self.toggle_chart_panel(self.palette_origin()),
            MenuAction::ChartInstrument => self.open_chart_search(),
            MenuAction::CycleInterval => self.cycle_interval(self.palette_origin()),
            MenuAction::ToggleVolume => self.toggle_chart_volume(self.palette_origin()),
            MenuAction::CycleIndicator => self.cycle_chart_indicator(self.palette_origin()),
            MenuAction::CycleMoversUniverse => self.cycle_movers_universe(),
            MenuAction::NewAlert => self.open_new_alert_search(),
            MenuAction::AlertHistory => {
                if let Some(alert) = self.selected_alert().cloned() {
                    self.open_alert_history(&alert);
                }
            }
            MenuAction::NewSearch => {
                let origin = self.palette_origin();
                self.modals
                    .push(Modal::Search(SearchState::from_pane(origin)));
            }
            MenuAction::ManageWatchlists => self.open_watchlist_manager(),
            MenuAction::NewWorkspace => self.open_palette_with_input("workspace new ".to_string()),
            MenuAction::RenameWorkspace => {
                self.open_palette_with_input("workspace rename ".to_string());
            }
            MenuAction::PaneRight => self.open_palette_with_input("pane right ".to_string()),
            MenuAction::PaneBelow => self.open_palette_with_input("pane below ".to_string()),
            MenuAction::PaneReplace => self.open_palette_with_input("pane replace ".to_string()),
            MenuAction::SwitchTheme => self.open_theme_picker(),
            MenuAction::TogglePrivacy => self.toggle_privacy(),
            MenuAction::RefreshAll => self.refresh_active(),
            MenuAction::Help => self.modals.push(Modal::Help(0)),
            MenuAction::Notes => self.open_notes(),
            MenuAction::SettingsPath => {
                let path = settings::config_file_path().map_or_else(
                    || "no config directory".to_string(),
                    |path| path.display().to_string(),
                );
                self.toast(ToastLevel::Info, format!("settings: {path}"));
            }
            MenuAction::Logout => self
                .modals
                .push(Modal::Confirm(Box::new(ConfirmState::plain(
                    "LOGOUT".to_string(),
                    vec![(
                        "Session".to_string(),
                        "revoke on Kite, clear saved credentials and exit".to_string(),
                    )],
                    PendingAction::Logout,
                )))),
            MenuAction::Quit => self.should_quit = true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::keys::tests::trading_chart_focused;
    use super::super::super::test_support::{H, W, render, test_app};
    use super::super::super::{
        ExecItem, KeyCode, KeyEvent, KeyModifiers, MenuAction, Modal, SearchPurpose,
    };
    use super::super::tests::{app_with_master, fresh_app, open, press, state, tabbed};
    use crate::tui::instruments::InstrumentStore;
    use crate::tui::workspace::PaneId;

    #[tokio::test]
    async fn palette_chart_rows_act_on_the_chart_they_were_opened_from() {
        let mut app = trading_chart_focused();
        let hidden = (app.chart_pane.interval(), app.chart_pane.volume());
        let leaf = (app.trading_chart.interval(), app.trading_chart.volume());

        for row in ["Cycle chart interval", "Toggle chart volume"] {
            open(&mut app, row);
            press(&mut app, KeyCode::Enter);
            assert!(app.modals.is_empty(), "{row} ran");
        }
        assert_ne!(app.trading_chart.interval(), leaf.0);
        assert_ne!(app.trading_chart.volume(), leaf.1);
        assert_eq!(
            (app.chart_pane.interval(), app.chart_pane.volume()),
            hidden,
            "the hidden Watch chart is untouched"
        );
    }

    #[test]
    fn the_new_alert_row_dispatches_the_picker_off_the_alerts_view() {
        let mut app = app_with_master();
        app.set_pane(PaneId::PortfolioPositions);
        open(&mut app, "New alert");
        assert!(matches!(
            state(&app).selected_item(),
            Some(ExecItem::Action(MenuAction::NewAlert))
        ));
        assert_eq!(state(&app).enter_effect(), Some("runs"));

        press(&mut app, KeyCode::Enter);
        let Some(Modal::Search(search)) = app.modals.last() else {
            panic!(
                "the row opens the instrument picker: {:?}",
                app.modals.last()
            );
        };
        assert_eq!(search.purpose, SearchPurpose::NewAlert);
        assert_eq!(
            app.focused_pane(),
            PaneId::PortfolioPositions,
            "the row switched no view"
        );

        let mut app = app_with_master();
        app.set_pane(PaneId::PortfolioPositions);
        assert_eq!(tabbed(&mut app, "New alert"), "alert ");
        assert!(matches!(
            state(&app).selected_item(),
            Some(ExecItem::Action(MenuAction::NewAlert))
        ));
    }

    #[tokio::test]
    async fn search_instrument_shows_the_pick_in_trading() {
        use super::super::super::test_support::master_inst;
        use crate::tui::marketwatch::WatchItem;
        let listed = WatchItem {
            exchange: "NSE".into(),
            tradingsymbol: "INFY".into(),
            instrument_token: 408_065,
            segment: "NSE".into(),
            ..WatchItem::default()
        };
        let first = WatchItem {
            tradingsymbol: "SBIN".into(),
            instrument_token: 779_521,
            ..listed.clone()
        };
        for (symbol, token) in [("INFY", 408_065), ("TCS", 2_953_217)] {
            let mut app = fresh_app(vec![first.clone(), listed.clone()]);
            app.instruments = Some(std::sync::Arc::new(InstrumentStore::new(vec![
                master_inst("NSE", "NSE", symbol, token),
            ])));
            app.set_pane(PaneId::PortfolioPositions);
            open(&mut app, "Search instrument");
            press(&mut app, KeyCode::Enter);
            assert!(matches!(app.modals.last(), Some(Modal::Search(_))));
            for c in symbol.chars() {
                press(&mut app, KeyCode::Char(c));
            }
            press(&mut app, KeyCode::Enter);
            assert!(app.modals.is_empty());
            assert_eq!(app.focused_pane(), PaneId::TradingWatch, "{symbol}");
            if symbol == "INFY" {
                assert_eq!(app.pane_row(PaneId::TradingWatch), 1, "INFY is selected");
                assert!(app.toasts().is_empty(), "nothing to report");
            }
        }
    }

    #[test]
    fn the_chart_any_instrument_row_opens_the_chart_picker() {
        let mut app = app_with_master();
        app.set_pane(PaneId::PortfolioPositions);
        open(&mut app, "Chart any");
        assert!(matches!(
            state(&app).selected_item(),
            Some(ExecItem::Action(MenuAction::ChartInstrument))
        ));
        press(&mut app, KeyCode::Enter);
        let Some(Modal::Search(search)) = app.modals.last() else {
            panic!("the row opens the chart picker: {:?}", app.modals.last());
        };
        assert_eq!(search.purpose, SearchPurpose::OpenChart);
    }

    #[test]
    fn a_non_tradable_index_is_still_refused_from_the_palette() {
        let mut app = app_with_master();

        open(&mut app, "buy nse:nifty 50");
        assert!(
            matches!(state(&app).selected_item(), Some(ExecItem::Order { .. })),
            "the index resolves as an order target: {:?}",
            state(&app).results
        );

        assert!(
            !state(&app).can_complete(),
            "a whitespace identity must not be written into an order"
        );

        press(&mut app, KeyCode::Enter);
        assert!(
            !matches!(app.modals.last(), Some(Modal::Ticket(_))),
            "indices are not tradable"
        );
    }

    #[test]
    fn logout_menu_requires_confirmation_then_sets_session_exit_flag() {
        let mut app = test_app();
        app.exec_menu_action(MenuAction::Logout);
        render(&app, W, H);
        let Some(Modal::Confirm(confirm)) = app.modals.pop() else {
            panic!("logout must open a confirmation modal");
        };
        assert!(!app.should_logout);
        app.key_confirm(
            KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
            confirm,
        );
        assert!(app.should_logout);
        assert!(!app.pending_action);

        assert!(app.modals.is_empty());
    }
    #[tokio::test]
    async fn simplification_regression_index_segments_are_case_insensitive() {
        let mut app = app_with_master();
        let mut instrument = app
            .instruments
            .as_ref()
            .unwrap()
            .by_token(256_265)
            .unwrap()
            .clone();
        instrument.segment = "indices".to_string();
        app.exec_palette(ExecItem::Order {
            side: super::super::super::Side::Buy,
            instrument,
            qty: None,
            price: None,
        });
        assert!(app.modals.is_empty());
        assert_eq!(
            app.toasts().back().unwrap().text,
            "indices are not tradable"
        );
    }
}
