use super::{App, Modal, ToastLevel};
use crate::app_api::screener::{self, ScreenerPreset};
use crate::tui::data::{self, Movers, MoversQuery};
use crate::tui::settings;
use crate::tui::workspace::PaneId;
use tokio::task::JoinHandle;

/// The pane loads one thing at a time: the preset list once, then rows.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum MoversLoad {
    #[default]
    Idle,
    Presets,
    Rows,
    /// Rows are loading for a preset or universe that is no longer selected.
    OutdatedRows,
}

impl App {
    pub fn ensure_movers(&mut self) -> Option<JoinHandle<()>> {
        if !self
            .workspaces
            .contains(self.workspace, PaneId::OverviewMovers)
            || self.movers.is_some()
        {
            return None;
        }
        self.refresh_movers()
    }

    pub(in crate::tui::app) fn refresh_movers(&mut self) -> Option<JoinHandle<()>> {
        if self.movers_load != MoversLoad::Idle {
            return None;
        }
        if !self.screener_presets.is_empty() {
            return Some(self.load_movers());
        }
        self.movers_load = MoversLoad::Presets;
        Some(data::spawn_load_screener_presets(
            self.client.clone(),
            self.events_tx.clone(),
        ))
    }

    fn load_movers(&mut self) -> JoinHandle<()> {
        self.movers_load = MoversLoad::Rows;
        let query = if let Some(key) = &self.movers_preset {
            MoversQuery::Preset(key.clone())
        } else {
            let (gainers, losers) = screener::mover_presets(&self.screener_presets);
            MoversQuery::Pair { gainers, losers }
        };
        data::spawn_refresh_movers(
            self.client.clone(),
            self.events_tx.clone(),
            self.movers_universe,
            query,
        )
    }

    fn clear_movers_rows(&mut self) {
        self.movers = None;
        self.movers_failed = None;
        self.movers_view.scroll_to_top();
    }

    /// Clears the rows of the old preset or universe and loads the new ones.
    /// Kite sees one request at a time however fast the trader cycles.
    fn movers_selection_changed(&mut self) {
        self.clear_movers_rows();
        if self.movers_load == MoversLoad::Rows {
            self.movers_load = MoversLoad::OutdatedRows;
        }
        self.refresh_movers();
    }

    /// Without the list, the pair falls back to built-in queries and a saved
    /// preset still runs by its key, so the rows load either way.
    pub(in crate::tui::app) fn on_screener_presets(
        &mut self,
        result: Result<Vec<ScreenerPreset>, String>,
    ) {
        self.screener_presets = result.unwrap_or_default();
        // Only a list the picker can use should suppress retries or reset a saved key.
        if self.ordered_movers_presets().next().is_none() {
            self.screener_presets.clear();
        }
        if let Some(key) = &self.movers_preset
            && !self.screener_presets.is_empty()
            && !self.screener_presets.iter().any(|p| p.key == *key)
        {
            let message =
                format!("Kite no longer has the {key} preset. Showing gainers and losers");
            self.toast(ToastLevel::Info, message);
            self.set_movers_preset(None);
            self.clear_movers_rows();
        }
        self.load_movers();
        if matches!(self.modals.last(), Some(Modal::Palette(state)) if state.is_preset_picker())
            && let Some(Modal::Palette(mut state)) = self.modals.pop()
        {
            let identity = state.selected_identity();
            self.rebuild_palette(&mut state, identity);
            self.modals.push(Modal::Palette(state));
        }
    }

    pub(in crate::tui::app) fn on_movers(&mut self, result: Result<Box<Movers>, String>) {
        let outdated = self.movers_load == MoversLoad::OutdatedRows;
        self.movers_load = MoversLoad::Idle;
        if outdated {
            self.refresh_movers();
            return;
        }
        match result {
            Ok(movers) => {
                self.movers_failed = None;
                self.movers = Some(*movers);
            }
            Err(err) => {
                self.movers_failed = Some(err.clone());
                self.handle_data_error(err);
            }
        }
    }

    pub(in crate::tui::app) fn no_presets_reason(&self) -> &'static str {
        if self.movers_load == MoversLoad::Presets {
            "Loading presets…"
        } else {
            "No presets available. Press r on Movers to retry"
        }
    }

    pub fn movers_label(&self) -> &str {
        let Some(key) = self.movers_preset.as_deref() else {
            return "Movers";
        };
        self.screener_presets
            .iter()
            .find(|p| p.key == key)
            .map_or(key, |p| p.name.as_str())
    }

    pub(in crate::tui::app) fn ordered_movers_presets(
        &self,
    ) -> impl Iterator<Item = (&'static str, &ScreenerPreset)> {
        ["Price action", "Fundamentals", "Other"]
            .into_iter()
            .flat_map(move |group| {
                self.screener_presets.iter().filter_map(move |p| {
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
        if keys.len() == 1 {
            self.toast(ToastLevel::Info, self.no_presets_reason());
            return;
        }
        if backwards {
            keys.reverse();
        }
        let key = crate::util::cycle_next(&keys, self.movers_preset.as_deref());
        self.select_movers_preset(key.map(str::to_owned));
    }

    pub(in crate::tui::app) fn select_movers_preset(&mut self, key: Option<String>) {
        self.set_movers_preset(key);
        self.movers_selection_changed();
    }

    fn set_movers_preset(&mut self, key: Option<String>) {
        self.movers_preset = key;
        if let Some(path) = self.settings_file()
            && let Err(err) = settings::save_movers_preset(&path, self.movers_preset.as_deref())
        {
            self.toast(
                ToastLevel::Error,
                format!("preset applied but not saved: {err}"),
            );
        }
    }

    pub(in crate::tui::app) fn cycle_movers_universe(&mut self) {
        let universe = self.movers_universe.cycle();
        self.movers_universe = universe;
        if let Some(path) = self.settings_file()
            && let Err(err) = settings::save_movers_universe(&path, universe)
        {
            self.toast(
                ToastLevel::Error,
                format!("movers universe applied but not saved: {err}"),
            );
        }
        self.toast(ToastLevel::Info, format!("movers: {}", universe.label()));
        self.movers_selection_changed();
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::test_app;
    use super::{App, MoversLoad, ScreenerPreset};
    use crate::tui::data::{DataEvent, Movers, MoversUniverse, ScreenerRow};
    use crate::tui::event::AppEvent;
    use crate::tui::workspace::PaneId;
    use crate::tui::workspace::Preset;

    async fn settle(app: &mut App, rx: &mut tokio::sync::mpsc::Receiver<AppEvent>) {
        while app.movers_load != MoversLoad::Idle {
            let event = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
                .await
                .expect("movers load in time")
                .expect("the channel stays open");
            app.on_event(event);
        }
    }

    fn preset(key: &str) -> ScreenerPreset {
        ScreenerPreset {
            key: key.into(),
            name: key.to_uppercase(),
            category: "fundamentals".into(),
            ..ScreenerPreset::default()
        }
    }

    fn focused_movers() -> App {
        let mut app = test_app();
        app.set_workspace(Preset::Overview);
        app.focus_pane_for_test(PaneId::OverviewMovers);
        app
    }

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
        app.refresh_movers();
        settle(&mut app, &mut rx).await;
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
        settle(&mut app, &mut rx).await;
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
        assert_eq!(app.movers_load, MoversLoad::Idle);

        app.switch_workspace(Preset::Overview);
        assert_ne!(
            app.movers_load,
            MoversLoad::Idle,
            "entering the Overview fetches"
        );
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
        app.movers_view.scroll_to_end();

        app.cycle_movers_universe();
        assert_eq!(app.movers_view.resolve(10, 2, None), 0, "back to the top");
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
    async fn fast_cycling_sends_one_request_at_a_time_and_ends_on_the_last_choice() {
        use super::super::{KeyCode, test_support::mock_app};
        let server = httpmock::MockServer::start_async().await;
        let mut mocks = Vec::new();
        for key in ["a", "b", "c"] {
            let body = serde_json::json!({"status":"success","data":{"results":[
                {"tradingsymbol":key,"last_price":100,"volume":1,"change_percent":1}
            ]}});
            mocks.push(
                server
                    .mock_async(|when, then| {
                        when.path(format!("/screener/presets/{key}"));
                        then.status(200).json_body(body);
                    })
                    .await,
            );
        }
        let (mut app, mut rx) = mock_app(&server);
        app.set_workspace(Preset::Overview);
        app.focus_pane_for_test(PaneId::OverviewMovers);
        settle(&mut app, &mut rx).await;
        app.screener_presets = ["a", "b", "c"].map(preset).to_vec();
        for _ in 0..3 {
            app.press(KeyCode::Char('p'));
        }
        assert_eq!(app.movers_load, MoversLoad::OutdatedRows);
        assert!(app.movers.is_none(), "no rows from a preset left behind");
        settle(&mut app, &mut rx).await;
        assert!(matches!(&app.movers, Some(Movers::Preset(rows)) if rows[0].tradingsymbol == "c"));
        for (mock, calls) in mocks.iter().zip([1, 0, 1]) {
            mock.assert_calls_async(calls).await;
        }
    }

    #[tokio::test]
    async fn an_outdated_failure_is_silent() {
        let mut app = focused_movers();
        app.screener_presets = vec![preset("a")];
        app.movers_load = MoversLoad::Rows;
        app.select_movers_preset(Some("a".into()));
        app.on_data(DataEvent::Movers(Err("bad query".into())));
        assert_eq!(app.movers_load, MoversLoad::Rows, "the new choice loads");
        assert!(app.movers_failed.is_none());
        assert!(app.visible_toast().is_none());
    }

    #[tokio::test]
    async fn cycling_without_the_list_keeps_the_saved_preset() {
        use super::super::KeyCode;
        let mut app = focused_movers();
        app.movers_preset = Some("quality".into());
        for load in [MoversLoad::Presets, MoversLoad::Idle] {
            app.movers_load = load;
            app.press(KeyCode::Char('p'));
            app.press(KeyCode::Char('P'));
            assert_eq!(app.movers_preset.as_deref(), Some("quality"));
        }
    }

    #[tokio::test]
    async fn a_saved_preset_that_kite_removed_gives_way_to_the_pair() {
        let mut app = focused_movers();
        app.movers_preset = Some("gone".into());
        app.on_data(DataEvent::ScreenerPresets(Err("offline".into())));
        assert_eq!(
            app.movers_preset.as_deref(),
            Some("gone"),
            "a failed list says nothing about the preset"
        );
        app.on_data(DataEvent::ScreenerPresets(Ok(vec![preset("quality")])));
        assert_eq!(app.movers_preset, None);
        assert!(app.visible_toast().is_some_and(|t| t.text.contains("gone")));
    }

    #[tokio::test]
    async fn unusable_presets_keep_the_saved_key_and_allow_retry() {
        let mut app = focused_movers();
        app.movers_preset = Some("quality".into());
        let presets =
            serde_json::from_str(r#"[{"key":null,"name":"Quality"},{"key":"other","name":null}]"#)
                .unwrap();
        app.on_screener_presets(Ok(presets));
        assert_eq!(app.movers_preset.as_deref(), Some("quality"));
        app.on_movers(Ok(Box::new(Movers::Preset(Vec::new()))));
        app.refresh_movers();
        assert_eq!(app.movers_load, MoversLoad::Presets);

        // An unnamed ranking can still supply the query for the default pair.
        let ranking = ScreenerPreset {
            order_by: "change_percent".into(),
            order: "desc".into(),
            query: "change_percent>1".into(),
            ..ScreenerPreset::default()
        };
        app.on_screener_presets(Ok(vec![ranking, preset("quality")]));
        assert_eq!(app.ordered_movers_presets().count(), 1);
        let (gainers, _) = super::screener::mover_presets(&app.screener_presets);
        assert_eq!(gainers.query, "change_percent>1");
    }

    #[tokio::test]
    async fn fallback_after_retry_clears_preset_rows_even_if_the_pair_fails() {
        let mut app = focused_movers();
        app.movers_preset = Some("quality".into());
        app.on_screener_presets(Err("offline".into()));
        app.on_movers(Ok(Box::new(Movers::Preset(vec![ScreenerRow {
            tradingsymbol: "INFY".into(),
            ..ScreenerRow::default()
        }]))));
        app.refresh_movers();
        app.on_screener_presets(Ok(vec![preset("other")]));
        assert_eq!(app.movers_preset, None);
        assert!(app.movers.is_none());
        app.on_movers(Err("pair failed".into()));
        assert!(app.movers.is_none());
        assert_eq!(app.movers_failed.as_deref(), Some("pair failed"));
    }

    #[tokio::test]
    async fn an_empty_list_is_asked_for_again() {
        let mut app = focused_movers();
        app.on_data(DataEvent::ScreenerPresets(Ok(Vec::new())));
        assert_eq!(app.movers_load, MoversLoad::Rows, "the pair still loads");
        app.on_data(DataEvent::Movers(Ok(Box::new(movers("INFY")))));
        app.refresh_movers();
        assert_eq!(app.movers_load, MoversLoad::Presets);
        app.on_data(DataEvent::ScreenerPresets(Ok(vec![preset("quality")])));
        app.on_data(DataEvent::Movers(Ok(Box::new(movers("INFY")))));
        app.refresh_movers();
        assert_eq!(app.movers_load, MoversLoad::Rows, "a loaded list is kept");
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
        let selection = |app: &App| match app.modals.last() {
            Some(Modal::Palette(state)) => state.selected_identity(),
            _ => panic!("expected an open picker"),
        };
        assert_eq!(selection(&app), Some(RowIdentity::MoversPreset(None)));
        app.refresh_movers();
        app.on_event(rx.recv().await.unwrap());
        assert_eq!(
            app.movers_load,
            MoversLoad::Rows,
            "the picker fills before the rows arrive"
        );
        assert_eq!(
            selection(&app),
            Some(RowIdentity::MoversPreset(Some("quality".into())))
        );
        app.press(KeyCode::Up);
        app.on_data(DataEvent::ScreenerPresets(Ok(vec![preset("quality")])));
        assert_eq!(selection(&app), Some(RowIdentity::MoversPreset(None)));
    }

    #[tokio::test]
    async fn rows_of_the_previous_universe_are_dropped() {
        let mut app = test_app();
        app.movers_load = MoversLoad::Rows;
        app.cycle_movers_universe();
        app.on_data(DataEvent::Movers(Ok(Box::new(movers("STALE")))));
        assert!(app.movers.is_none());
        assert_ne!(app.movers_load, MoversLoad::Idle, "the new universe loads");
    }

    #[test]
    fn movers_failure_releases_the_inflight_interlock() {
        let mut app = test_app();
        app.movers_load = MoversLoad::Rows;
        app.on_data(DataEvent::Movers(Err(
            "kite API error InputException (HTTP 400): bad query".to_string(),
        )));
        assert_eq!(app.movers_load, MoversLoad::Idle);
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

    #[tokio::test]
    async fn cycling_the_universe_clears_a_previous_failure() {
        let mut app = test_app();
        app.movers_failed = Some("boom".to_string());
        app.cycle_movers_universe();
        assert!(app.movers_failed.is_none());
    }
}
