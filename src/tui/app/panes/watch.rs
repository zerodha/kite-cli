use super::super::{App, Modal, PaneId, SearchState, Side, ToastLevel, marketwatch};
use crate::tui::marketwatch::WatchItem;
use crate::tui::pane_state;
use crossterm::event::{KeyCode, KeyEvent};
use std::cell::Cell;

impl App {
    pub fn watch_items(&self) -> &[WatchItem] {
        self.watch_pane.rows(&self.watch)
    }

    pub fn watch_view(&self) -> marketwatch::Watch<'_, '_> {
        self.watch.watch(self.watch_pane.watch())
    }

    pub fn watch_rows_of(&self, pane: PaneId) -> &[WatchItem] {
        self.watch_instance(pane)
            .map(|instance| instance.rows(&self.watch))
            .unwrap_or_default()
    }

    pub fn watch_view_of(&self, pane: PaneId) -> marketwatch::Watch<'_, '_> {
        self.watch
            .watch(self.watch_instance(pane).and_then(|pane| pane.watch()))
    }

    pub fn watch_viewport_of(&self, pane: PaneId) -> &Cell<usize> {
        self.watch_instance(pane)
            .unwrap_or(&self.watch_pane)
            .viewport()
    }

    pub(in crate::tui::app) fn watch_instance(
        &self,
        pane: PaneId,
    ) -> Option<&pane_state::WatchPane> {
        (pane == PaneId::TradingWatch).then_some(&self.watch_pane)
    }

    pub(in crate::tui::app) fn watch_instance_mut(
        &mut self,
        pane: PaneId,
    ) -> Option<(&mut pane_state::WatchPane, &marketwatch::State)> {
        (pane == PaneId::TradingWatch).then_some((&mut self.watch_pane, &self.watch))
    }

    pub(in crate::tui::app) fn key_watch(&mut self, pane: PaneId, key: KeyEvent) {
        let selected = || -> Option<WatchItem> {
            self.watch_instance(pane)
                .and_then(|instance| instance.selected(&self.watch))
                .cloned()
        };
        match key.code {
            KeyCode::Char('/') => {
                self.modals
                    .push(Modal::Search(SearchState::from_pane(pane)));
            }
            KeyCode::Char(']') => self.cycle_watchlist(1),
            KeyCode::Char('[') => self.cycle_watchlist(-1),
            KeyCode::Char('w') => self.open_watchlist_manager(),

            KeyCode::Char('J') => self.move_watch_row(pane, 1),
            KeyCode::Char('K') => self.move_watch_row(pane, -1),
            KeyCode::Char('d') => self.remove_watch_row(pane),
            KeyCode::Char('b' | 's') => {
                let Some(item) = selected() else {
                    return;
                };
                if item.is_index() {
                    self.toast(ToastLevel::Error, "indices are not tradable");
                    return;
                }
                let side = if key.code == KeyCode::Char('b') {
                    Side::Buy
                } else {
                    Side::Sell
                };
                self.open_ticket(
                    side,
                    item.exchange,
                    item.tradingsymbol,
                    item.instrument_token,
                    0,
                    None,
                );
            }
            KeyCode::Char('g') => {
                let Some(item) = selected() else {
                    return;
                };
                if item.is_index() {
                    self.toast(ToastLevel::Error, "indices are not tradable");
                    return;
                }
                self.open_gtt_ticket(
                    Side::Buy,
                    item.exchange,
                    item.tradingsymbol,
                    item.instrument_token,
                    0,
                    None,
                    None,
                    None,
                    None,
                );
            }

            KeyCode::Char('a') => {
                if let Some(item) = selected() {
                    self.open_alert_form(
                        &item.exchange,
                        &item.tradingsymbol,
                        item.instrument_token,
                        &item.segment,
                    );
                }
            }
            _ => {}
        }
    }

    #[cfg(test)]
    pub fn set_watch_for_test(&mut self, watch: marketwatch::State) {
        match watch.remembered().cloned() {
            Some(id) => self.watch_pane.open(id),
            None => self.watch_pane.close(),
        }
        self.watch = watch;
        self.reconcile_watch();
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::test_support::{char_key, click, render, screen};
    use super::super::super::{App, Modal};
    use crate::tui::marketwatch::{State as WatchState, WatchItem};
    use crate::tui::notes::Pad;
    use crate::tui::settings::Settings;
    use crate::tui::workspace::{PaneId, Preset};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use kiteconnect::KiteConnect;
    use serde_json::json;

    fn app(watch: WatchState) -> App {
        let (events_tx, _events_rx) = tokio::sync::mpsc::channel(8);
        let client = KiteConnect::builder("test-key")
            .access_token(kiteconnect::AccessToken::new("token").unwrap())
            .build()
            .expect("dummy client builds");
        App::new(
            client,
            events_tx,
            watch,
            Pad::default(),
            true,
            &Settings::default(),
        )
    }

    #[test]
    fn help_bottom_navigation_uses_the_rendered_maximum() {
        let mut app = app(WatchState::test_loaded(Vec::new()));
        app.set_pane(PaneId::TradingWatch);

        app.help_max_scroll.set(5);
        app.modals.push(Modal::Help(0));
        app.on_key(KeyEvent::new(KeyCode::Char('G'), KeyModifiers::NONE));
        assert!(matches!(app.modals.last(), Some(Modal::Help(5))));
        app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        assert!(matches!(app.modals.last(), Some(Modal::Help(4))));
    }

    #[tokio::test]
    async fn z_maximizes_the_watch_pane_and_a_row_move_drops_the_chart_scan() {
        let mut app = app(WatchState::test_loaded(vec![
            WatchItem {
                exchange: "NSE".into(),
                tradingsymbol: "INFY".into(),
                instrument_token: 408_065,
                ..WatchItem::default()
            },
            WatchItem {
                exchange: "NSE".into(),
                tradingsymbol: "RELIANCE".into(),
                instrument_token: 738_561,
                ..WatchItem::default()
            },
        ]));
        app.set_workspace(Preset::Trading);
        app.on_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE));
        assert_eq!(
            app.workspaces.maximized(Preset::Trading),
            Some(PaneId::TradingWatch)
        );
        app.on_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE));
        assert_eq!(app.workspaces.maximized(Preset::Trading), None);

        app.trading_chart.set_cursor(Some(1_704_080_700));
        app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(app.trading_chart.selected_candle(), None);
    }

    const ROWS: [&str; 5] = ["INFY", "TCS", "GOLDBEES", "NIFTY", "SBIN"];

    /// A zoomed watchlist of the groups, holding `ROWS` in order.
    fn grouped_app(groups: &[(Option<&str>, usize)]) -> App {
        let mut symbols = ROWS.iter().enumerate();
        let groups: Vec<_> = groups
            .iter()
            .enumerate()
            .map(|(id, (name, len))| {
                let items: Vec<_> = symbols
                    .by_ref()
                    .take(*len)
                    .map(|(i, symbol)| {
                        json!({
                            "id": format!("ITEM:{i}"), "tradingsymbol": symbol,
                            "exchange": "NSE", "instrument_token": i + 1
                        })
                    })
                    .collect();
                json!({"id": format!("GROUP:{id}"), "name": name, "items": items})
            })
            .collect();
        let mut state = WatchState::test_loaded(Vec::new());
        let detail = json!({"name": "Core", "groups": groups});
        state.test_set_detail(serde_json::from_value(detail).unwrap());
        let mut app = app(state);
        app.set_workspace(Preset::Trading);
        app.on_key(char_key('z'));
        app
    }

    fn core() -> App {
        grouped_app(&[(Some("Default"), 2), (Some("Hedges"), 1), (Some("F&O"), 2)])
    }

    fn lines(app: &App, height: u16) -> Vec<String> {
        screen(app, 80, height)
            .lines()
            .map(|line| line.trim_matches(['│', '║', '▶', ' ']).to_owned())
            .collect()
    }

    #[test]
    fn each_group_has_its_name_and_size_above_its_rows() {
        let lines = lines(&core(), 24);
        let first = lines.iter().position(|line| line == "Default (2)").unwrap();
        for (line, start) in lines[first..].iter().zip([
            "Default (2)",
            "NSE:INFY",
            "NSE:TCS",
            "Hedges (1)",
            "NSE:GOLDBEES",
            "F&O (2)",
            "NSE:NIFTY",
            "NSE:SBIN",
        ]) {
            assert!(line.starts_with(start), "{start}: {line:?}");
        }
    }

    #[test]
    fn a_group_name_has_the_colour_it_has_on_kite_web() {
        use ratatui::style::Color;
        let colors = [json!("COLOR_4"), json!("COLOR_99"), json!(null)];
        let groups: Vec<_> = (0..)
            .zip(colors)
            .map(|(i, color)| {
                json!({"id": format!("GROUP:{i}"), "name": format!("Group{i}"), "color": color,
                    "items": [{"id": format!("ITEM:{i}"), "tradingsymbol": ROWS[i],
                        "exchange": "NSE", "instrument_token": i + 1}]})
            })
            .collect();
        let mut state = WatchState::test_loaded(Vec::new());
        let detail = json!({"name": "Core", "groups": groups});
        state.test_set_detail(serde_json::from_value(detail).unwrap());
        let mut app = app(state);
        app.set_workspace(Preset::Trading);
        app.on_key(char_key('z'));

        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|frame| crate::tui::ui::draw(frame, &app))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let row_of = |needle: &str| {
            (0..24)
                .map(|y| (0..80).map(|x| &buffer[(x, y)]).collect::<Vec<_>>())
                .find(|row| {
                    let text: String = row.iter().map(|cell| cell.symbol()).collect();
                    text.contains(needle)
                })
                .unwrap()
        };
        let filled = |needle: &str| -> String {
            row_of(needle)
                .iter()
                .filter(|cell| cell.bg == Color::Indexed(71))
                .map(|cell| cell.symbol())
                .collect()
        };
        assert_eq!(filled("Group0 "), " Group0 ", "only the name is filled");
        for plain in ["Group1 (1)", "Group2 (1)", "NSE:INFY"] {
            assert_eq!(filled(plain), "", "{plain}");
        }
    }

    #[test]
    fn a_list_with_one_group_has_no_header() {
        let text = lines(&grouped_app(&[(Some("Default"), 5)]), 24).join("\n");
        assert!(text.contains("NSE:INFY"), "{text}");
        assert!(!text.contains("Default"), "{text}");
    }

    #[test]
    fn a_group_without_a_name_or_without_rows_reads_clearly() {
        let text = lines(
            &grouped_app(&[(Some("Default"), 0), (None, 3), (Some("F&O"), 2)]),
            24,
        )
        .join("\n");
        assert!(text.contains("Unnamed group (3)"), "{text}");
        assert!(
            !text.contains("Default"),
            "an empty group is left out: {text}"
        );
    }

    #[tokio::test]
    async fn clicks_pick_the_drawn_row_and_never_a_group_header() {
        // The table scrolls at the smaller height.
        for height in [24, 11] {
            let mut app = core();
            let (mut rows, mut headers) = (0, 0);
            for selected in (0..ROWS.len()).rev() {
                for row in 3..height - 2 {
                    app.set_selection_in(PaneId::TradingWatch, selected);
                    let line = lines(&app, height)[usize::from(row)].clone();
                    let drawn = ROWS
                        .iter()
                        .position(|symbol| line.starts_with(&format!("NSE:{symbol} ")));
                    click(&mut app, 80, height, 10, row);
                    let picked = app.pane_row(PaneId::TradingWatch);
                    assert_eq!(picked, drawn.unwrap_or(selected), "{line}");
                    rows += usize::from(drawn.is_some());
                    headers += usize::from(line.ends_with(')'));
                }
            }
            assert!(rows > 0 && headers > 0, "{height} drew both kinds");
        }
    }

    #[tokio::test]
    async fn scrolling_back_to_a_groups_first_row_shows_its_header() {
        let mut app = core();
        app.on_key(char_key('G'));
        assert!(!lines(&app, 9).join("\n").contains("Default (2)"));
        for _ in 0..ROWS.len() {
            app.on_key(char_key('k'));
            render(&app, 80, 9);
        }
        assert!(lines(&app, 9).join("\n").contains("Default (2)"));
    }
}
