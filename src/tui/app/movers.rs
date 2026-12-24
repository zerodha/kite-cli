use super::{App, ToastLevel};
use crate::tui::data;
use crate::tui::settings;
use crate::tui::workspace::PaneId;
use tokio::task::JoinHandle;

impl App {
    pub fn ensure_movers(&mut self) -> Option<JoinHandle<()>> {
        if !self
            .workspaces
            .contains(self.workspace, PaneId::OverviewMovers)
            || self.movers.is_some()
            || self.movers_inflight
        {
            return None;
        }
        Some(self.refresh_movers())
    }

    pub(in crate::tui::app) fn refresh_movers(&mut self) -> JoinHandle<()> {
        self.movers_request = self.movers_request.wrapping_add(1);
        self.movers_inflight = true;
        data::spawn_refresh_movers(
            self.client.clone(),
            self.events_tx.clone(),
            self.movers_universe,
            self.mover_presets.clone(),
            self.movers_preset.clone(),
            self.movers_request,
        )
    }

    pub fn movers_label(&self) -> &str {
        let Some(key) = self.movers_preset.as_deref() else {
            return "Movers";
        };
        self.mover_presets
            .catalog()
            .unwrap_or_default()
            .iter()
            .find(|p| p.key == key)
            .map_or(key, |p| p.name.as_str())
    }

    pub(in crate::tui::app) fn ordered_movers_presets(
        &self,
    ) -> impl Iterator<Item = (&'static str, &crate::app_api::screener::ScreenerPreset)> {
        let catalog = self.mover_presets.catalog().unwrap_or_default();
        ["Price action", "Fundamentals", "Other"]
            .into_iter()
            .flat_map(move |group| {
                catalog.iter().filter_map(move |p| {
                    let category = match p.category.as_str() {
                        "price_action" => "Price action",
                        "fundamentals" => "Fundamentals",
                        _ => "Other",
                    };
                    (category == group && !p.key.is_empty() && !p.name.is_empty())
                        .then_some((group, p))
                })
            })
    }

    pub(in crate::tui::app) fn cycle_movers_preset(&mut self, backwards: bool) {
        // None is the paired Gainers + Losers entry at the top of the picker.
        let mut keys = vec![None];
        keys.extend(
            self.ordered_movers_presets()
                .map(|(_, p)| Some(p.key.as_str())),
        );
        if keys.len() == 1 && self.movers_preset.is_none() {
            let message = if self.movers_inflight {
                "Loading presets…"
            } else {
                "No presets available. Press r to retry"
            };
            self.toast(ToastLevel::Info, message);
            return;
        }
        if backwards {
            keys.reverse();
        }
        let key = crate::util::cycle_next(&keys, self.movers_preset.as_deref());
        self.select_movers_preset(key.map(str::to_owned));
    }

    pub(in crate::tui::app) fn select_movers_preset(&mut self, key: Option<String>) {
        self.movers_preset = key;
        self.movers = None;
        self.movers_failed = None;
        if let Some(path) = self.settings_file()
            && let Err(err) = settings::save_movers_preset(&path, self.movers_preset.as_deref())
        {
            self.toast(
                ToastLevel::Error,
                format!("preset applied but not saved: {err}"),
            );
        }
        self.refresh_movers();
    }

    fn next_movers_universe(&mut self) {
        self.movers_universe = self.movers_universe.cycle();
        self.movers = None;

        self.movers_inflight = false;

        self.movers_failed = None;
    }

    pub(in crate::tui::app) fn cycle_movers_universe(&mut self) {
        self.next_movers_universe();
        let universe = self.movers_universe;
        if let Some(path) = self.settings_file()
            && let Err(err) = settings::save_movers_universe(&path, universe)
        {
            self.toast(
                ToastLevel::Error,
                format!("movers universe applied but not saved: {err}"),
            );
        }
        self.toast(ToastLevel::Info, format!("movers: {}", universe.label()));
        self.refresh_movers();
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::test_app;
    use crate::tui::data::{DataEvent, Movers, MoversUniverse, ScreenerRow};
    use crate::tui::workspace::PaneId;
    use crate::tui::workspace::Preset;

    #[tokio::test]
    async fn movers_picker_filters_computed_presets_and_keeps_the_universe() {
        use super::super::{KeyCode, KeyEvent, KeyModifiers, Modal, test_support::mock_app};
        use httpmock::{Method::GET, MockServer};
        use serde_json::json;

        let server = MockServer::start_async().await;
        server.mock_async(|when, then| {
            when.method(GET).path("/screener/presets");
            then.status(200).json_body(json!({"status":"success","data":{"presets":[
                {"key":"top_gainers","name":"Top Gainers","type":"price_action"},
                {"key":"quality","name":"Quality Stocks","type":"fundamentals","has_computation":true}
            ]}}));
        }).await;
        server
            .mock_async(|when, then| {
                when.path("/screener/instruments");
                then.status(200)
                    .json_body(json!({"status":"success","data":{"results":[]}}));
            })
            .await;
        let preset = server
            .mock_async(|when, then| {
                when.method(GET)
                    .path("/screener/presets/quality")
                    .query_param("tags", "Nifty 500");
                then.status(200)
                    .json_body(json!({"status":"success","data":{"results":[
                        {"tradingsymbol":"INFY","last_price":100,"volume":123,"change_percent":-2}
                    ]}}));
            })
            .await;
        let (mut app, mut rx) = mock_app(&server);
        app.set_workspace(Preset::Overview);
        app.focus_pane_for_test(PaneId::OverviewMovers);
        app.movers_universe = MoversUniverse::Nifty500;
        app.refresh_movers().await.unwrap();
        app.on_event(rx.recv().await.unwrap());
        app.on_key(KeyEvent::new(
            KeyCode::Char('P'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        ));
        assert!(app.modals.is_empty());
        let picker = KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL);
        app.on_key(picker);
        assert!(
            matches!(app.modals.last(), Some(Modal::Palette(state)) if state.is_preset_picker() && state.results.len() == 5)
        );
        for c in "quality".chars() {
            app.press(KeyCode::Char(c));
        }
        app.press(KeyCode::Enter);
        assert_eq!(app.movers_label(), "Quality Stocks");
        app.on_data(DataEvent::Movers {
            request: app.movers_request,
            preset: None,
            universe: app.movers_universe,
            result: Ok(Box::new(movers("STALE"))),
        });
        assert!(app.movers.is_none() && app.movers_inflight);
        let event = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        app.on_event(event);
        preset.assert_calls_async(1).await;
        assert!(
            matches!(&app.movers, Some(Movers::Preset(rows)) if rows[0].tradingsymbol == "INFY")
        );
        app.on_key(picker);
        assert!(
            matches!(app.modals.last(), Some(Modal::Palette(state)) if state.is_preset_picker())
        );
        app.press(KeyCode::Esc);
        assert_eq!(app.movers_label(), "Quality Stocks");
        app.press(KeyCode::Char('p'));
        assert_eq!(app.movers_label(), "Movers");
        app.on_key(KeyEvent::new(KeyCode::Char('P'), KeyModifiers::SHIFT));
        assert_eq!(app.movers_label(), "Quality Stocks");
        app.press(KeyCode::Char('P'));
        assert_eq!(app.movers_label(), "Top Gainers");
        app.press(KeyCode::Char('p'));
        assert_eq!(app.movers_label(), "Quality Stocks");
        app.on_key(picker);
        app.press(KeyCode::Char('+'));
        app.press(KeyCode::Enter);
        assert_eq!(app.movers_label(), "Movers");
        assert_eq!(app.movers_universe, MoversUniverse::Nifty500);
    }

    #[tokio::test]
    async fn entering_the_overview_fetches_the_movers() {
        let mut app = test_app();
        app.show_pane(PaneId::OrdersBook);
        assert!(app.movers.is_none());
        assert!(!app.movers_inflight);

        app.switch_workspace(Preset::Overview);
        assert!(app.movers_inflight, "entering the Overview fetches");
    }

    fn movers(symbol: &str) -> Movers {
        Movers::Pair {
            gainers: vec![ScreenerRow {
                tradingsymbol: symbol.into(),
                last_price: 100.0,
                change_percent: 5.0,
                volume: 1000.0,
            }],
            losers: Vec::new(),
        }
    }

    #[tokio::test]
    async fn cycling_the_movers_universe_invalidates_the_old_rows() {
        let mut app = test_app();
        let path = std::env::temp_dir().join(format!("kite-movers-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        app.settings_path = Some(path.clone());
        assert_eq!(app.movers_universe, MoversUniverse::Nifty50);
        app.movers = Some(movers("LGEINDIA"));

        app.cycle_movers_universe();
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("read settings")).unwrap();
        assert_eq!(saved["movers_universe"], "nifty100");
        std::fs::remove_file(path).expect("remove scratch settings");
        assert_eq!(app.movers_universe, MoversUniverse::Nifty100);
        assert!(
            app.movers.is_none(),
            "rows for the previous universe must not survive the cycle"
        );
    }

    #[tokio::test]
    async fn revisiting_a_preset_ignores_the_first_requests_success_and_failure() {
        let server = httpmock::MockServer::start_async().await;
        let (mut app, _rx) = super::super::test_support::mock_app(&server);
        app.select_movers_preset(Some("a".into()));
        let old = app.movers_request;
        app.select_movers_preset(Some("b".into()));
        app.select_movers_preset(Some("a".into()));
        let latest = app.movers_request;
        let reply = |request, result| DataEvent::Movers {
            request,
            universe: app.movers_universe,
            preset: Some("a".into()),
            result,
        };
        let early = reply(old, Err("stale failure".into()));
        let fresh = reply(latest, Ok(Box::new(Movers::Preset(Vec::new()))));
        let late = reply(old, Ok(Box::new(movers("STALE"))));
        app.on_data(early);
        assert!(app.movers_inflight);
        assert!(app.movers_failed.is_none());
        assert!(app.visible_toast().is_none());
        app.on_data(fresh);
        assert!(!app.movers_inflight);
        app.on_data(late);
        assert!(matches!(&app.movers, Some(Movers::Preset(rows)) if rows.is_empty()));
    }

    #[tokio::test]
    async fn a_late_catalog_restores_the_saved_preset_until_the_user_moves() {
        use super::super::{KeyCode, Modal, RowIdentity, test_support::mock_app};
        use serde_json::json;
        let server = httpmock::MockServer::start_async().await;
        server
            .mock_async(|when, then| {
                when.path("/screener/presets");
                then.status(200)
                    .json_body(json!({"status":"success","data":{"presets":[
                        {"key":"quality","name":"Quality Stocks","type":"fundamentals"}
                    ]}}));
            })
            .await;
        server
            .mock_async(|when, then| {
                when.path("/screener/presets/quality");
                then.status(200)
                    .json_body(json!({"status":"success","data":{"results":[]}}));
            })
            .await;
        let (mut app, mut rx) = mock_app(&server);
        app.movers_preset = Some("quality".into());
        app.open_movers_presets();
        let selection = |app: &super::App| match app.modals.last() {
            Some(Modal::Palette(state)) => state.selected_identity(),
            _ => panic!("expected an open picker"),
        };
        assert_eq!(selection(&app), Some(RowIdentity::MoversPreset(None)));
        app.refresh_movers().await.unwrap();
        app.on_event(rx.recv().await.unwrap());
        assert_eq!(
            selection(&app),
            Some(RowIdentity::MoversPreset(Some("quality".into())))
        );
        app.press(KeyCode::Up);
        app.refresh_movers().await.unwrap();
        app.on_event(rx.recv().await.unwrap());
        assert_eq!(selection(&app), Some(RowIdentity::MoversPreset(None)));
    }

    #[test]
    fn movers_reply_for_a_stale_universe_is_ignored() {
        let mut app = test_app();
        app.next_movers_universe();

        app.movers_inflight = true;
        app.on_data(DataEvent::Movers {
            request: app.movers_request,
            preset: None,
            universe: MoversUniverse::Nifty50,
            result: Ok(Box::new(movers("STALE"))),
        });
        assert!(
            app.movers.is_none(),
            "a reply for the abandoned universe must be dropped"
        );
        assert!(
            app.movers_inflight,
            "a stale reply must not release the interlock held by the current fetch"
        );

        app.on_data(DataEvent::Movers {
            request: app.movers_request,
            preset: None,
            universe: MoversUniverse::Nifty100,
            result: Ok(Box::new(movers("FRESH"))),
        });
        assert_eq!(
            app.movers.as_ref().and_then(|m| match m {
                Movers::Pair { gainers, .. } => Some(gainers[0].tradingsymbol.as_str()),
                Movers::Preset(_) | Movers::Closed => None,
            }),
            Some("FRESH")
        );
    }

    #[test]
    fn movers_failure_releases_the_inflight_interlock() {
        let mut app = test_app();
        app.movers_inflight = true;
        app.on_data(DataEvent::Movers {
            request: app.movers_request,
            preset: None,
            universe: app.movers_universe,
            result: Err("kite API error InputException (HTTP 400): bad query".to_string()),
        });
        assert!(!app.movers_inflight);
        assert!(app.movers.is_none());

        assert_eq!(
            app.movers_failed.as_deref(),
            Some("kite API error InputException (HTTP 400): bad query"),
            "the failure, and why, must outlive the toast"
        );
        assert!(
            app.visible_toast()
                .is_some_and(|t| t.text.contains("bad query")),
            "the screener failure must reach the user"
        );

        assert!(app.ws_fatal.is_none());
    }

    #[test]
    fn movers_failure_for_a_stale_universe_is_ignored() {
        let mut app = test_app();
        app.next_movers_universe();
        app.movers_inflight = true;
        app.on_data(DataEvent::Movers {
            request: app.movers_request,
            preset: None,
            universe: MoversUniverse::Nifty500,
            result: Err("kite API error InputException (HTTP 400): bad query".to_string()),
        });
        assert!(
            app.movers_inflight,
            "the current fetch must keep its interlock"
        );
        assert!(
            app.movers_failed.is_none(),
            "the panel must not report a stale failure"
        );
        assert!(
            app.visible_toast().is_none(),
            "no toast for an abandoned universe"
        );
    }

    #[test]
    fn cycling_the_universe_clears_a_previous_failure() {
        let mut app = test_app();
        app.movers_failed = Some("boom".to_string());
        app.next_movers_universe();
        assert!(app.movers_failed.is_none());
    }
}
