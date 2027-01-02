use super::super::{
    App, CHAIN_UNDERLYINGS, Modal, PaneId, SearchPurpose, SearchState, Side, ToastLevel,
};
use crate::instruments::contract_name;
use crate::tui::format;
#[cfg(test)]
use crate::tui::instruments::OptionChain;
use crate::tui::instruments::{Instrument, OptionLeg};
use crate::tui::pane_state;
use crossterm::event::{KeyCode, KeyEvent};

impl App {
    /// Net quantity of the open positions in a contract. Products are summed,
    /// so `Some(0)` means they offset, while a closed position is `None`.
    pub fn open_quantity(&self, token: u32) -> Option<i64> {
        self.positions_net()
            .iter()
            .filter(|position| position.instrument_token == token && position.quantity != 0)
            .map(|position| position.quantity)
            .reduce(|sum, quantity| sum + quantity)
    }

    pub fn chain_pane_of(&self, pane: PaneId) -> Option<&pane_state::ChainPane> {
        (pane == PaneId::DerivativesChain).then_some(&self.derivatives_chain)
    }

    pub(in crate::tui::app) fn chain_instance_mut(
        &mut self,
        pane: PaneId,
    ) -> Option<&mut pane_state::ChainPane> {
        (pane == PaneId::DerivativesChain).then_some(&mut self.derivatives_chain)
    }

    pub(in crate::tui::app) fn key_chain(&mut self, pane: PaneId, key: KeyEvent) {
        match key.code {
            KeyCode::Char('[') => self.cycle_chain_expiry(pane, -1),
            KeyCode::Char(']') => self.cycle_chain_expiry(pane, 1),
            KeyCode::Char('u') => self.cycle_chain_underlying(pane, 1),
            KeyCode::Char('o') => self.toggle_chain_oi_lots(),
            KeyCode::Char('S') => self.reverse_chain_strikes(pane),
            KeyCode::Char('/') => {
                self.modals.push(Modal::Search(SearchState {
                    purpose: SearchPurpose::ChainUnderlying,
                    ..SearchState::from_pane(pane)
                }));
            }
            KeyCode::Char('h') => self.set_chain_call_focus(pane, true),
            KeyCode::Char('l') => self.set_chain_call_focus(pane, false),
            KeyCode::Char('b') => self.open_chain_ticket(pane, Side::Buy),
            KeyCode::Char('s') => self.open_chain_ticket(pane, Side::Sell),

            KeyCode::Char('a') => self.open_chain_alert(pane),
            _ => {}
        }
    }

    fn toggle_chain_oi_lots(&mut self) {
        self.option_oi_lots = !self.option_oi_lots;
        if let Some(path) = self.settings_file()
            && let Err(err) = crate::tui::settings::save_option_oi_lots(&path, self.option_oi_lots)
        {
            self.toast(
                ToastLevel::Error,
                format!("open interest unit applied but not saved: {err}"),
            );
            return;
        }
        self.toast(
            ToastLevel::Info,
            if self.option_oi_lots {
                "open interest: lots"
            } else {
                "open interest: quantity"
            },
        );
    }

    fn reverse_chain_strikes(&mut self, pane: PaneId) {
        let Some(instance) = self.chain_instance_mut(pane) else {
            return;
        };
        let order = instance.strike_order().reversed();
        instance.set_strike_order(order);
        self.hit.borrow_mut().invalidate();
        if let Some(path) = self.settings_file()
            && let Err(err) = crate::tui::settings::save_option_strike_order(&path, order)
        {
            self.toast(
                ToastLevel::Error,
                format!("strike order applied but not saved: {err}"),
            );
            return;
        }
        self.toast(
            ToastLevel::Info,
            match order {
                pane_state::StrikeOrder::LowestFirst => "strikes: lowest first",
                pane_state::StrikeOrder::HighestFirst => "strikes: highest first",
            },
        );
    }

    pub(in crate::tui::app) fn set_chain_call_focus(&mut self, pane: PaneId, call: bool) {
        let Some(instance) = self.chain_instance_mut(pane) else {
            return;
        };
        if instance.call_focus() != call {
            instance.set_call_focus(call);
            // Both sides are subscribed already; only the leg chart changes.
            self.ensure_candles(false);
        }
    }

    /// Whether the workspace shows the chain, or a chart that follows it.
    pub(in crate::tui::app) fn reads_the_chain(&self) -> bool {
        [
            PaneId::DerivativesChain,
            PaneId::DerivativesChart,
            PaneId::DerivativesLeg,
        ]
        .into_iter()
        .any(|pane| self.pane_on_screen(pane))
    }

    pub(in crate::tui::app) fn ensure_chain(&mut self) {
        if self.reads_the_chain()
            && self.derivatives_chain.chain().is_none()
            && self.instruments.is_some()
        {
            self.rebuild_chain(PaneId::DerivativesChain);
        } else {
            self.sync_subscriptions();
        }
    }

    pub(in crate::tui::app) fn rebuild_chain(&mut self, pane: PaneId) {
        let Some(store) = self.instruments.clone() else {
            if let Some(instance) = self.chain_instance_mut(pane) {
                instance.clear();
            }
            return;
        };
        let Some(instance) = self.chain_pane_of(pane) else {
            return;
        };
        let today = today_ist();
        let underlying = instance.underlying().to_string();
        let chain = store.option_chain(&underlying, instance.exchange(), instance.expiry(), &today);
        let spot_token = store
            .option_spot(&underlying, &chain.exchange)
            .map(|inst| inst.instrument_token);
        let spot = spot_token.and_then(|token| self.live_ltp(token));
        if let Some(instance) = self.chain_instance_mut(pane) {
            instance.install(chain, spot_token, spot);
        }
        self.sync_subscriptions();
    }

    fn cycle_chain_expiry(&mut self, pane: PaneId, delta: isize) {
        let Some(chain) = self.chain_pane_of(pane).and_then(|i| i.chain()) else {
            return;
        };
        if chain.expiries.is_empty() {
            return;
        }
        let len = chain.expiries.len().cast_signed();
        let cur = chain
            .expiry
            .as_ref()
            .and_then(|exp| chain.expiries.iter().position(|e| e == exp))
            .unwrap_or(0)
            .cast_signed();
        let next = (cur + delta).rem_euclid(len) as usize;
        let expiry = chain.expiries[next].clone();
        if let Some(instance) = self.chain_instance_mut(pane) {
            instance.set_expiry(Some(expiry));
        }
        self.rebuild_chain(pane);
    }

    pub(in crate::tui::app) fn set_chain_underlying(
        &mut self,
        pane: PaneId,
        name: String,
        exchange: Option<String>,
    ) {
        if name.is_empty() {
            return;
        }
        let Some(instance) = self.chain_pane_of(pane) else {
            return;
        };
        if name.eq_ignore_ascii_case(instance.underlying())
            && exchange.as_deref() == instance.exchange()
        {
            return;
        }

        if let Some(store) = self.instruments.clone() {
            let today = today_ist();
            let probe = store.option_chain(&name, exchange.as_deref(), None, &today);
            if probe.rows.is_empty() {
                self.toast(ToastLevel::Error, format!("no option chain for {name}"));
                return;
            }
        }
        self.set_chain_underlying_to(pane, name, exchange);
    }

    fn cycle_chain_underlying(&mut self, pane: PaneId, delta: isize) {
        let Some(instance) = self.chain_pane_of(pane) else {
            return;
        };
        let idx = CHAIN_UNDERLYINGS
            .iter()
            .position(|u| *u == instance.underlying())
            .unwrap_or(0)
            .cast_signed();
        let next = (idx + delta).rem_euclid(CHAIN_UNDERLYINGS.len().cast_signed()) as usize;
        self.set_chain_underlying_to(pane, CHAIN_UNDERLYINGS[next].to_string(), None);
    }

    pub(in crate::tui::app) fn set_chain_underlying_to(
        &mut self,
        pane: PaneId,
        name: String,
        exchange: Option<String>,
    ) {
        let Some(instance) = self.chain_instance_mut(pane) else {
            return;
        };
        instance.set_underlying(name, exchange);
        self.rebuild_chain(pane);
        let Some(instance) = self.chain_pane_of(pane) else {
            return;
        };
        let message = match instance.chain() {
            Some(chain) => format!("chain: {}", chain.title()),
            None => format!("chain: {}", instance.underlying()),
        };
        self.toast(ToastLevel::Info, message);
    }

    fn chain_focused_leg(&mut self, pane: PaneId) -> Option<OptionLeg> {
        let instance = self.chain_pane_of(pane)?;
        let call_focus = instance.call_focus();
        match instance.focused_leg()? {
            Ok(leg) => Some(leg),
            Err(strike) => {
                self.toast(
                    ToastLevel::Error,
                    format!(
                        "no {} at {}",
                        if call_focus { "call" } else { "put" },
                        format::price(strike),
                    ),
                );
                None
            }
        }
    }

    fn open_chain_ticket(&mut self, pane: PaneId, side: Side) {
        let Some(leg) = self.chain_focused_leg(pane) else {
            return;
        };
        self.open_ticket(
            side,
            leg.exchange,
            leg.tradingsymbol,
            leg.instrument_token,
            0,
            None,
        );
    }

    fn open_chain_alert(&mut self, pane: PaneId) {
        let Some(leg) = self.chain_focused_leg(pane) else {
            return;
        };
        self.open_alert_form(&leg.exchange, &leg.tradingsymbol, leg.instrument_token, "");
    }

    pub(in crate::tui::app) fn recenter_chain(&mut self) {
        if !self.reads_the_chain() {
            return;
        }
        let Some(token) = self.derivatives_chain.spot_token() else {
            return;
        };
        let spot = self.live_ltp(token);
        if self.derivatives_chain.recenter(spot) {
            self.sync_subscriptions();
        }
    }

    #[cfg(test)]
    pub fn set_chain_for_test(&mut self, chain: OptionChain) {
        self.derivatives_chain.install(chain, None, None);
    }

    pub fn chain_atm_strike_of(&self, pane: PaneId) -> Option<f64> {
        let instance = self.chain_pane_of(pane)?;
        // Without a spot, the cursor starts in the middle, which is not the ATM.
        let spot = self.live_ltp(instance.spot_token()?)?;
        let row = instance.atm_row(Some(spot))?;
        instance.rows().get(row).map(|row| row.strike)
    }
}

pub(in crate::tui::app) use crate::tui::format::today_ist;

/// The underlying of a search result, with the exchange when the result is
/// itself a derivative: MCX and NCO both list `GOLD`.
pub(in crate::tui::app) fn underlying_of(inst: &Instrument) -> (String, Option<String>) {
    if (inst.segment.ends_with("-OPT") || inst.segment.ends_with("-FUT")) && !inst.name.is_empty() {
        return (inst.name.clone(), Some(inst.exchange.clone()));
    }
    let name = if inst.is_index() {
        contract_name(&inst.tradingsymbol)
    } else {
        &inst.tradingsymbol
    };
    (name.to_string(), None)
}

#[cfg(test)]
mod tests {
    use super::super::super::test_support::{
        H, W, chain_inst, char_key, click, ltp_tick, master_inst, mock_app, position, region_of,
        render, row_offset, screen, test_app, text_at,
    };
    use super::super::super::{App, Modal, ui};
    use super::underlying_of;
    use crate::tui::candles::SeriesKey;
    use crate::tui::data::ChartInterval;
    use crate::tui::event::AppEvent;
    use crate::tui::workspace::PaneId;
    use crate::tui::workspace::Preset;
    use crossterm::event::KeyCode;
    use kiteconnect::ticker::{Tick, TickerEvent};
    use std::time::Duration;
    use tokio::sync::mpsc;

    fn test_chain() -> crate::tui::instruments::OptionChain {
        use crate::instruments::{OptionLeg, OptionRow};
        let leg = |token: u32, tradingsymbol: String| OptionLeg {
            instrument_token: token,
            tradingsymbol,
            exchange: "NFO".into(),
            lot_size: 50,
            tick_size: 0.05,
        };
        crate::tui::instruments::OptionChain {
            underlying: "NIFTY".into(),
            exchange: "NFO".into(),
            expiries: vec!["2026-09-24".into(), "2026-10-29".into()],
            expiry: Some("2026-09-24".into()),
            rows: (0..6)
                .map(|i| {
                    let strike = 24000 + i * 100;
                    OptionRow {
                        strike: f64::from(strike),
                        call: Some(leg(1000 + i, format!("NIFTY{strike}CE"))),
                        put: Some(leg(2000 + i, format!("NIFTY{strike}PE"))),
                    }
                })
                .collect(),
        }
    }

    #[test]
    fn option_oi_units_toggle_and_persist() {
        let mut app = test_app();
        app.set_workspace(Preset::Derivatives);
        app.set_pane(PaneId::DerivativesChain);
        let path = std::env::temp_dir().join(format!("kite-option-oi-{}.json", std::process::id()));
        app.settings_path = Some(path.clone());

        app.on_key(char_key('o'));
        assert!(app.option_oi_lots);
        assert_eq!(
            crate::tui::settings::from_json(&std::fs::read_to_string(&path).unwrap())
                .option_oi_lots,
            Some(true)
        );

        app.on_key(char_key('o'));
        assert!(!app.option_oi_lots);
        assert_eq!(
            crate::tui::settings::from_json(&std::fs::read_to_string(&path).unwrap())
                .option_oi_lots,
            Some(false)
        );
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn reversed_strikes_are_saved_and_a_click_picks_the_strike_drawn_there() {
        let mut app = priced_workspace();
        app.list_contracts_for_test(&[("NFO", "NIFTY24500CE", 1005)]);
        let path =
            std::env::temp_dir().join(format!("kite-option-strikes-{}.json", std::process::id()));
        app.settings_path = Some(path.clone());
        app.set_pane(PaneId::DerivativesChain);
        let saved = || {
            crate::tui::settings::from_json(&std::fs::read_to_string(&path).unwrap())
                .option_strikes_descending
        };
        // The rows of the ladder, not the header line above it.
        let line_of = |app: &App, strike: &str| {
            let text = screen(app, 160, 45);
            let line = text
                .lines()
                .position(|line| line.contains(strike) && line.contains("99.99L"))
                .unwrap_or_else(|| panic!("no {strike} in {text}"));
            u16::try_from(line).unwrap()
        };
        assert!(line_of(&app, "24,000") < line_of(&app, "24,500"));

        app.on_key(char_key('S'));
        assert_eq!(saved(), Some(true));
        let top = line_of(&app, "24,500");
        assert!(top < line_of(&app, "24,000"));
        let selected = app.derivatives_chain.selected().map(|row| row.strike);
        assert_eq!(selected, Some(24_000.0), "the selection stays");

        click(&mut app, 160, 45, 5, top);
        app.on_key(char_key('b'));
        let Some(Modal::Ticket(ticket)) = app.modals.last() else {
            panic!("no ticket: {:?}", app.modals.last());
        };
        assert_eq!(ticket.instrument_token, 1005, "the 24,500 call");
        app.modals.clear();

        app.on_key(char_key('S'));
        assert_eq!(saved(), Some(false));
        assert!(line_of(&app, "24,000") < line_of(&app, "24,500"));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn the_rows_stay_put_until_the_selection_reaches_an_edge() {
        let mut chain = test_chain();
        let leg = chain.rows[0].clone();
        chain.rows = (0..100)
            .map(|i| crate::instruments::OptionRow {
                strike: 20_000.0 + f64::from(i) * 100.0,
                ..leg.clone()
            })
            .collect();
        let mut app = test_app();
        app.set_workspace(Preset::Derivatives);
        app.set_pane(PaneId::DerivativesChain);
        let spot = Some(24_012.0);
        app.derivatives_chain.install(chain, Some(256_265), spot);
        let rows = |app: &App| {
            render(app, 160, 45);
            let region = region_of(app, |action| {
                matches!(
                    action,
                    ui::HitAction::Rows {
                        list: ui::HitList::Chain { .. },
                        ..
                    }
                )
            });
            (region.rect, row_offset(region))
        };
        let (area, first) = rows(&app);
        let (atm, visible) = (40, usize::from(area.height));
        assert!(visible > 10, "{area:?}");
        assert_eq!(first, atm - visible / 2, "a new chain opens on the ATM");

        for line in [1, area.height - 2, 3] {
            click(&mut app, 160, 45, area.x, area.y + line);
            let clicked = first + usize::from(line);
            assert_eq!(app.derivatives_chain.display_row(), clicked);
            assert_eq!(rows(&app).1, first, "a click on line {line}");
        }
        for _ in 0..3 {
            app.on_key(char_key('k'));
            assert_eq!(rows(&app).1, first, "k within the rows on screen");
        }
        app.on_key(char_key('k'));
        assert_eq!(rows(&app).1, first - 1, "k at the top edge");

        app.on_key(char_key('S'));
        let (_, reversed) = rows(&app);
        let row = app.derivatives_chain.display_row();
        assert_eq!(reversed, row - visible / 2, "S shows the selection");

        let chain = app.derivatives_chain.chain().unwrap().clone();
        app.derivatives_chain.install(chain, Some(256_265), None);
        rows(&app);
        assert!(app.derivatives_chain.recenter(spot));
        let row = app.derivatives_chain.display_row();
        assert_eq!(rows(&app).1, row - visible / 2, "the first spot price");
    }

    /// The Option Chain workspace with a spot, prices on every leg and candles
    /// for the spot, the 24,000 call and the 24,000 put.
    fn priced_workspace() -> App {
        let mut app = test_app();
        app.set_workspace(Preset::Derivatives);
        app.derivatives_chain
            .install(test_chain(), Some(256_265), None);
        app.derivatives_chain.select(0);
        app.sync_subscriptions();
        let mut ticks = vec![ltp_tick(256_265, 24_212.35)];
        for i in 0..6u32 {
            for (token, price) in [(1000 + i, 312.4), (2000 + i, 98.75)] {
                let mut tick = ltp_tick(token, price + f64::from(i));
                tick.close = Some(100.0);
                tick.oi = Some(9_999_000);
                ticks.push(tick);
            }
        }
        app.on_ws(TickerEvent::Ticks(ticks));
        for (token, base) in [(256_265, 24_000.0), (1000, 300.0), (2000, 90.0)] {
            let bars = (0..40u32)
                .map(|i| {
                    let open = base + f64::from(i % 7);
                    crate::tui::data::test_models::candle_at(
                        &format!("2026-09-22 10:{i:02}:00"),
                        open,
                        open + 3.0,
                        open - 2.0,
                        open + 1.0,
                        100,
                    )
                })
                .collect();
            app.candles
                .insert(SeriesKey::new(token, ChartInterval::M5), bars);
        }
        app
    }

    #[test]
    fn a_chain_has_no_atm_strike_until_its_spot_has_a_price() {
        let mut app = test_app();
        app.set_workspace(Preset::Derivatives);
        for spot in [None, Some(256_265)] {
            app.derivatives_chain.install(test_chain(), spot, None);
            assert_eq!(app.chain_atm_strike_of(PaneId::DerivativesChain), None);
            let text = screen(&app, 200, 45);
            assert!(text.contains("24,300"), "the chain is drawn: {text}");
            assert!(!text.contains("ATM"), "{text}");
        }
        app.on_ws(TickerEvent::Ticks(vec![ltp_tick(256_265, 24_212.35)]));
        assert_eq!(
            app.chain_atm_strike_of(PaneId::DerivativesChain),
            Some(24_200.0)
        );
        assert!(screen(&app, 200, 45).contains("ATM"));
    }

    #[tokio::test]
    async fn a_custom_workspace_streams_and_draws_the_chain_as_the_preset_does() {
        use crate::tui::workspace::{Custom, Slot, Template, WorkspaceId};
        let mut app = priced_workspace();
        let preset = app.desired_subscriptions();
        assert!(preset.contains_key(&1000) && preset.contains_key(&2005));
        let tree = app.workspaces.tree(app.workspace(), &app.splits);
        app.workspaces
            .set_custom(Slot::ALL[0], Custom::new("Copy".into(), tree));
        app.switch_workspace(WorkspaceId::Custom(Slot::ALL[0]));
        assert_eq!(app.desired_subscriptions(), preset);

        let scalper = Template::Scalper.tree().expect("Scalper has a layout");
        app.workspaces
            .set_custom(Slot::ALL[1], Custom::new("Scalper".into(), scalper));
        app.switch_workspace(WorkspaceId::Custom(Slot::ALL[1]));
        app.on_key(char_key('l'));
        let text = screen(&app, 160, 45);
        assert!(text.contains("Leg chart | NFO:NIFTY24000PE | 5m"), "{text}");
        assert!(text.contains("Open orders"), "{text}");
        assert!(app.desired_subscriptions().contains_key(&2000));

        app.switch_workspace(Preset::Overview);
        assert!(!app.desired_subscriptions().contains_key(&2000));
    }

    #[test]
    fn the_leg_chart_follows_the_strike_and_side_without_stale_candles() {
        let mut app = priced_workspace();
        let text = screen(&app, 160, 45);
        assert!(text.contains("Chart | NSE:NIFTY | 5m"), "{text}");
        assert!(text.contains("Leg chart | NFO:NIFTY24000CE | 5m"), "{text}");
        assert!(!text.contains("no candle data"), "{text}");

        app.on_key(char_key('l'));
        let text = screen(&app, 160, 45);
        assert!(text.contains("Leg chart | NFO:NIFTY24000PE | 5m"), "{text}");
        assert!(!text.contains("NIFTY24000CE"), "{text}");

        app.on_key(char_key('j'));
        let text = screen(&app, 160, 45);
        assert!(text.contains("Chart | NSE:NIFTY | 5m"), "{text}");
        assert!(text.contains("Leg chart | NFO:NIFTY24100PE | 5m"), "{text}");
        assert_eq!(
            text.matches("loading candles…").count(),
            1,
            "the new leg waits for its own candles: {text}"
        );
        assert_eq!(app.hit.borrow().charts.len(), 1, "only the spot has bars");
    }

    #[test]
    fn a_strike_without_the_focused_leg_charts_nothing() {
        let mut app = test_app();
        app.set_workspace(Preset::Derivatives);
        let mut chain = test_chain();
        chain.rows[0].put = None;
        app.set_chain_for_test(chain);
        app.derivatives_chain.select(0);
        app.sync_subscriptions();
        assert!(app.derivatives_leg.target().is_some());

        app.on_key(char_key('l'));
        assert!(app.derivatives_leg.target().is_none());
        let text = screen(&app, 160, 45);
        assert!(text.contains("  Leg chart ─"), "{text}");
        assert!(text.contains("Follows the chain's strike"), "{text}");
    }

    #[test]
    fn c_keeps_the_zoom_on_whichever_of_the_two_it_shows() {
        let mut app = priced_workspace();
        app.on_key(char_key('z'));
        let zoomed = screen(&app, 160, 45);

        app.on_key(char_key('c'));
        let leg = screen(&app, 160, 45);
        assert!(leg.contains("Leg chart | NFO:NIFTY24000CE"), "{leg}");
        assert!(!leg.contains("STRIKE"), "{leg}");

        app.on_key(char_key('c'));
        assert_eq!(
            app.workspaces.maximized(Preset::Derivatives),
            Some(PaneId::DerivativesChain)
        );
        // The header clock can move between the two frames.
        let body = |text: &str| text.lines().skip(1).map(String::from).collect::<Vec<_>>();
        assert_eq!(body(&screen(&app, 160, 45)), body(&zoomed));
    }

    #[test]
    fn the_leg_waits_for_the_first_spot_before_asking_for_candles() {
        let mut app = test_app();
        app.set_workspace(Preset::Derivatives);
        app.derivatives_chain
            .install(test_chain(), Some(256_265), None);
        app.candles
            .insert(SeriesKey::new(256_265, ChartInterval::M5), Vec::new());
        render(&app, 160, 45);
        app.sync_subscriptions();
        assert_eq!(app.derivatives_chain.display_row(), 3, "a stand-in");
        assert_eq!(app.candle_requests.queued(), []);

        // The spot lands on the stand-in itself, so the row does not move.
        app.on_ws(TickerEvent::Ticks(vec![ltp_tick(256_265, 24_300.0)]));
        app.on_event(AppEvent::Timer);
        assert_eq!(
            app.candle_requests.inflight(),
            Some(SeriesKey::new(1003, ChartInterval::M5))
        );
    }

    #[test]
    fn every_index_underlying_charts_its_spot() {
        use crate::tui::instruments::InstrumentStore;
        // (underlying, exchange, segment, spot symbol, token), as the instrument list has them.
        let spots = [
            ("NIFTY", "NSE", "INDICES", "NIFTY 50", 256_265),
            ("BANKNIFTY", "NSE", "INDICES", "NIFTY BANK", 260_105),
            ("SENSEX", "BSE", "INDICES", "SENSEX", 265),
            ("BANKEX", "BSE", "INDICES", "BANKEX", 274_441),
            ("SENSEX50", "BSE", "INDICES", "SNSX50", 286_729),
            ("FOCIT", "BSE", "INDICES", "BSE FOCUSED IT", 421_641),
            ("RELIANCE", "NSE", "NSE", "RELIANCE", 738_561),
        ];
        let mut rows = vec![master_inst("BSE", "BSE", "RELIANCE", 128_083_204)];
        for (at, (underlying, exchange, segment, symbol, token)) in spots.iter().enumerate() {
            rows.push(master_inst(exchange, segment, symbol, *token));
            let mut leg = chain_inst(&format!("{underlying}CE"), underlying, "BFO-OPT");
            leg.instrument_token = 1000 + u32::try_from(at).unwrap();
            leg.exchange = if *exchange == "BSE" { "BFO" } else { "NFO" }.into();
            leg.instrument_type = "CE".into();
            leg.strike = Some(100.0);
            leg.expiry = Some("2099-12-31".into());
            rows.push(leg);
        }
        let mut app = test_app();
        app.set_workspace(Preset::Derivatives);
        app.instruments = Some(std::sync::Arc::new(InstrumentStore::new(rows)));
        for (underlying, exchange, _, _, token) in spots {
            app.set_chain_underlying_to(PaneId::DerivativesChain, underlying.into(), None);
            assert_eq!(
                app.derivatives_chain.spot_token(),
                Some(token),
                "{underlying}"
            );
            let text = screen(&app, 160, 45);
            assert!(
                text.contains(&format!("Chart | {exchange}:{underlying} | 5m")),
                "{text}"
            );
        }

        // Search lists the index by its own symbol, not by its contracts' name.
        for (underlying, _, _, symbol, token) in spots {
            app.set_chain_underlying_to(PaneId::DerivativesChain, "NONE".into(), None);
            app.on_key(char_key('/'));
            for c in symbol.chars() {
                app.on_key(char_key(c));
            }
            let Some(Modal::Search(search)) = app.modals.last_mut() else {
                panic!("/ opens the search");
            };
            search.selected = search
                .results
                .iter()
                .position(|inst| inst.instrument_token == token)
                .unwrap_or_else(|| panic!("{symbol} is found"));
            app.press(KeyCode::Enter);
            assert_eq!(app.derivatives_chain.underlying(), underlying, "{symbol}");
            assert_eq!(app.derivatives_chain.spot_token(), Some(token), "{symbol}");
        }
    }

    /// MCX and NCO list `GOLD` options with the same expiry, strike and symbol.
    #[test]
    fn a_chain_keeps_the_exchange_of_the_contract_picked_in_search() {
        use crate::tui::instruments::InstrumentStore;
        let mut rows = vec![master_inst("NSE", "NSE", "GOLD", 7)];
        for (exchange, base) in [("MCX", 100), ("NCO", 200)] {
            for (at, kind) in ["CE", "PE"].into_iter().enumerate() {
                let symbol = format!("GOLD27JAN169000{kind}");
                let mut leg = chain_inst(&symbol, "GOLD", &format!("{exchange}-OPT"));
                leg.instrument_token = base + u32::try_from(at).unwrap();
                leg.exchange = exchange.into();
                leg.instrument_type = kind.into();
                leg.strike = Some(169_000.0);
                leg.expiry = Some("2099-01-29".into());
                rows.push(leg);
            }
        }
        let store = std::sync::Arc::new(InstrumentStore::new(rows));
        let pane = PaneId::DerivativesChain;
        for (picked, exchange, token) in [
            (None, "MCX", 100),
            (Some(100), "MCX", 100),
            (Some(200), "NCO", 200),
        ] {
            let mut app = test_app();
            app.set_workspace(Preset::Derivatives);
            app.instruments = Some(store.clone());
            let (name, on) = picked.map_or(("GOLD".to_string(), None), |token| {
                underlying_of(store.by_token(token).unwrap())
            });
            app.set_chain_underlying(pane, name, on);
            assert_eq!(app.derivatives_chain.spot_token(), None, "an NSE stock");
            let text = screen(&app, 160, 45);
            assert!(text.contains(&format!("GOLD {exchange} · ")), "{text}");

            app.on_key(char_key('b'));
            let Some(Modal::Ticket(ticket)) = app.modals.last() else {
                panic!("no ticket for {picked:?}");
            };
            assert_eq!(
                (ticket.exchange.as_str(), ticket.instrument_token),
                (exchange, token),
                "{picked:?}"
            );
        }

        // The same name on the other exchange is a different chain.
        let mut app = test_app();
        app.set_workspace(Preset::Derivatives);
        app.instruments = Some(store);
        app.set_chain_underlying(pane, "GOLD".into(), Some("MCX".into()));
        app.set_chain_underlying(pane, "GOLD".into(), Some("NCO".into()));
        assert!(app.derivatives_chain.has_leg(200));
        assert!(!app.derivatives_chain.has_leg(100));
        let text = screen(&app, 160, 45);
        assert!(text.contains("chain: GOLD NCO"), "{text}");
    }

    /// MCX is shown by default, then picked. If MCX later drops the contracts,
    /// the chain must not move to NCO.
    #[test]
    fn a_picked_exchange_outlives_an_instrument_refresh() {
        use crate::tui::instruments::InstrumentStore;
        let leg = |exchange: &str, token| {
            let mut leg = chain_inst("GOLD27JAN169000CE", "GOLD", &format!("{exchange}-OPT"));
            leg.instrument_token = token;
            leg.exchange = exchange.into();
            leg.instrument_type = "CE".into();
            leg.strike = Some(169_000.0);
            leg.expiry = Some("2099-01-29".into());
            leg
        };
        let pane = PaneId::DerivativesChain;
        let mut app = test_app();
        app.set_workspace(Preset::Derivatives);
        app.instruments = Some(std::sync::Arc::new(InstrumentStore::new(vec![
            leg("MCX", 100),
            leg("NCO", 200),
        ])));
        app.set_chain_underlying(pane, "GOLD".into(), None);
        app.set_chain_underlying(pane, "GOLD".into(), Some("MCX".into()));
        assert!(app.derivatives_chain.has_leg(100));

        app.instruments = Some(std::sync::Arc::new(InstrumentStore::new(vec![leg(
            "NCO", 200,
        )])));
        app.rebuild_chain(pane);
        assert!(!app.derivatives_chain.has_leg(200));
        let text = screen(&app, 160, 45);
        assert!(text.contains("No options for GOLD"), "{text}");
        app.on_key(char_key('b'));
        assert!(!matches!(app.modals.last(), Some(Modal::Ticket(_))));
    }

    #[test]
    fn choosing_a_side_charts_the_leg_without_a_spot_price() {
        let mut app = test_app();
        app.set_workspace(Preset::Derivatives);
        app.derivatives_chain
            .install(test_chain(), Some(256_265), None);
        render(&app, 160, 45);
        app.sync_subscriptions();

        app.on_key(char_key('l'));
        let text = screen(&app, 160, 45);
        assert!(text.contains("Leg chart | NFO:NIFTY24300PE"), "{text}");
    }

    fn legs_app(app: &mut App) {
        app.set_workspace(Preset::Derivatives);
        app.set_chain_for_test(test_chain());
        app.set_selection(0);
        render(app, 160, 45);
        app.on_event(AppEvent::Timer);
    }

    #[tokio::test]
    async fn a_reconnect_refetches_the_shown_leg_and_each_revisited_one() {
        let server = httpmock::MockServer::start_async().await;
        let any = mock_history(&server).await;
        let (mut app, mut events) = mock_app(&server);
        legs_app(&mut app);
        let [first, second] = [1000, 1001].map(|token| SeriesKey::new(token, ChartInterval::M5));
        app.on_ws(TickerEvent::Connected);
        settle(&mut app, &mut events).await;
        app.on_key(char_key('j'));
        settle(&mut app, &mut events).await;
        assert!(app.candles.contains(first) && app.candles.contains(second));
        any.assert_calls_async(2).await;

        app.on_ws(TickerEvent::Reconnecting {
            attempt: 1,
            delay: Duration::from_secs(1),
            reason: "connection lost".into(),
        });
        assert!(app.candles.contains(first), "kept while the gap lasts");
        app.on_ws(TickerEvent::Connected);
        assert!(!app.candles.contains(first) && !app.candles.contains(second));
        assert_eq!(app.candle_requests.inflight(), Some(second));
        assert_eq!(app.candle_requests.queued(), [], "only the shown leg");

        settle(&mut app, &mut events).await;
        any.assert_calls_async(3).await;
        app.on_key(char_key('k'));
        settle(&mut app, &mut events).await;
        assert!(app.candles.contains(first));
        any.assert_calls_async(4).await;
    }

    #[tokio::test]
    async fn a_reconnect_reloads_every_chart_on_screen() {
        for (preset, charts) in [(Preset::Trading, 1), (Preset::Derivatives, 2)] {
            let server = httpmock::MockServer::start_async().await;
            let any = mock_history(&server).await;
            let (mut app, mut events) = mock_app(&server);
            app.watch.test_push(crate::tui::marketwatch::WatchItem {
                exchange: "NSE".into(),
                tradingsymbol: "INFY".into(),
                instrument_token: 408_065,
                ..Default::default()
            });
            app.set_workspace(preset);
            app.derivatives_chain
                .install(test_chain(), Some(256_265), None);
            app.derivatives_chain.select(0);
            render(&app, 160, 45);
            app.on_ws(TickerEvent::Connected);
            app.sync_subscriptions();
            settle(&mut app, &mut events).await;
            any.assert_calls_async(charts).await;

            app.on_ws(TickerEvent::Reconnecting {
                attempt: 1,
                delay: Duration::from_secs(1),
                reason: "connection lost".into(),
            });
            app.on_ws(TickerEvent::Connected);
            settle(&mut app, &mut events).await;
            assert_eq!(any.calls_async().await, 2 * charts, "{preset:?}");
        }
    }

    #[tokio::test]
    async fn only_the_recently_charted_legs_keep_their_candles() {
        let server = httpmock::MockServer::start_async().await;
        let _any = mock_history(&server).await;
        let (mut app, mut events) = mock_app(&server);
        legs_app(&mut app);
        settle(&mut app, &mut events).await;
        for key in ['l', 'j', 'h', 'j', 'l', 'j', 'h', 'j', 'l'] {
            app.on_key(char_key(key));
            settle(&mut app, &mut events).await;
        }

        let kept: Vec<u32> = (1000..1006)
            .chain(2000..2006)
            .filter(|token| {
                app.candles
                    .contains(SeriesKey::new(*token, ChartInterval::M5))
            })
            .collect();
        assert_eq!(kept, [1001, 1002, 1003, 1004, 2001, 2002, 2003, 2004]);
    }

    #[test]
    fn c_swaps_the_ladder_and_the_leg_chart_on_a_small_terminal() {
        let mut app = priced_workspace();
        let chain = screen(&app, 80, 24);
        assert!(chain.contains("24,000"), "{chain}");
        assert!(chain.contains("c:leg chart"), "{chain}");
        assert!(!chain.contains("Chart |"), "{chain}");

        app.on_key(char_key('c'));
        let leg = screen(&app, 80, 24);
        assert!(leg.contains("Leg chart | NFO:NIFTY24000CE | 5m"), "{leg}");
        assert!(!leg.contains("STRIKE"), "{leg}");

        app.on_key(char_key('c'));
        assert_eq!(screen(&app, 80, 24), chain);
    }

    async fn mock_history(server: &httpmock::MockServer) -> httpmock::Mock<'_> {
        server
            .mock_async(|when, then| {
                when.method(httpmock::Method::GET)
                    .path_includes("/instruments/historical/");
                then.status(200)
                    .header("content-type", "application/json")
                    .body(r#"{"status":"success","data":{"candles":[["2026-09-22T09:15:00+0530",10,11,9,10,5]]}}"#);
            })
            .await
    }

    /// Lets the debounce lapse and applies every candle reply it releases.
    async fn settle(app: &mut App, events: &mut mpsc::Receiver<AppEvent>) {
        app.candle_requests.settle_for_test();
        app.on_event(AppEvent::Timer);
        while app.candle_requests.inflight().is_some() {
            let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
                .await
                .expect("the candles arrive")
                .expect("the channel stays open");
            app.on_event(event);
        }
    }

    #[tokio::test]
    async fn a_hidden_leg_chart_fetches_only_once_it_is_shown() {
        let server = httpmock::MockServer::start_async().await;
        let any = mock_history(&server).await;
        let (mut app, mut events) = mock_app(&server);
        app.set_workspace(Preset::Derivatives);
        app.set_chain_for_test(test_chain());
        app.set_selection(0);
        render(&app, 80, 24);

        for _ in 0..3 {
            app.on_key(char_key('j'));
            settle(&mut app, &mut events).await;
        }
        assert_eq!(app.candle_requests.queued(), []);
        any.assert_calls_async(0).await;

        app.on_key(char_key('c'));
        let key = SeriesKey::new(1003, ChartInterval::M5);
        assert_eq!(app.candle_requests.inflight(), Some(key), "loads at once");
        assert!(screen(&app, 80, 24).contains("loading candles…"));
        settle(&mut app, &mut events).await;
        assert!(app.candles.contains(key));
        any.assert_calls_async(1).await;

        app.on_key(char_key('c'));
        app.on_key(char_key('j'));
        settle(&mut app, &mut events).await;
        any.assert_calls_async(1).await;

        render(&app, 160, 45);
        app.on_event(AppEvent::Timer);
        let [shown, next] = [1004, 1005].map(|token| SeriesKey::new(token, ChartInterval::M5));
        assert_eq!(
            app.candle_requests.inflight(),
            Some(shown),
            "a resize that reveals the pane asks for it"
        );
        app.on_key(char_key('j'));
        assert_eq!(app.candle_requests.queued(), [next]);
        app.on_key(char_key('z'));
        assert_eq!(
            app.candle_requests.queued(),
            [],
            "zooming the chain hides it"
        );
        settle(&mut app, &mut events).await;
        any.assert_calls_async(2).await;
    }

    #[tokio::test]
    async fn walking_the_strikes_fetches_the_first_leg_and_the_one_it_stops_on() {
        let server = httpmock::MockServer::start_async().await;
        let any = mock_history(&server).await;
        let (mut app, mut events) = mock_app(&server);
        app.set_workspace(Preset::Derivatives);
        app.set_chain_for_test(test_chain());
        app.set_selection(0);
        render(&app, 160, 45);

        for _ in 0..5 {
            app.on_key(char_key('j'));
            app.candle_requests.hold_for_test();
            app.on_event(AppEvent::Timer);
        }
        app.on_key(char_key('l'));
        app.candle_requests.hold_for_test();
        app.on_event(AppEvent::Timer);
        let first = SeriesKey::new(1001, ChartInterval::M5);
        let last = SeriesKey::new(2005, ChartInterval::M5);
        assert_eq!(app.candle_requests.inflight(), Some(first));
        assert_eq!(app.candle_requests.queued(), [last]);

        settle(&mut app, &mut events).await;
        settle(&mut app, &mut events).await;
        assert!(app.candles.contains(last));
        any.assert_calls_async(2).await;

        app.on_key(char_key('k'));
        settle(&mut app, &mut events).await;
        any.assert_calls_async(3).await;

        app.on_key(char_key('j'));
        settle(&mut app, &mut events).await;
        any.assert_calls_async(3).await;
    }

    #[test]
    fn position_marks_follow_each_positions_refresh() {
        let mut app = priced_workspace();
        let refresh = |app: &mut App, rows: Vec<crate::tui::data::Position>| {
            let mut positions = crate::tui::data::test_models::positions();
            positions.net = rows;
            app.on_data(crate::tui::data::DataEvent::Positions(Ok(positions)));
            screen(app, 80, 24)
        };
        let held = |token, quantity| position("ANY", token, quantity, 0.0, 100.0, 100.0);

        let text = refresh(&mut app, vec![held(1001, 75), held(2001, -150)]);
        assert!(text.contains("+P 24,100  -P"), "{text}");

        let text = refresh(&mut app, vec![held(1001, 0), held(2001, -150)]);
        assert!(!text.contains("+P"), "{text}");
        assert!(text.contains("24,100  -P"), "{text}");

        let text = refresh(&mut app, Vec::new());
        assert!(!text.contains("-P"), "{text}");
    }

    #[tokio::test]
    async fn the_first_spot_recentres_the_derivatives_chain() {
        let mut app = test_app();
        app.set_workspace(Preset::Derivatives);
        let mut chain = test_chain();
        chain.rows.truncate(3);
        for (row, strike) in chain.rows.iter_mut().zip([100.0, 200.0, 300.0]) {
            row.strike = strike;
        }
        app.derivatives_chain.install(chain, Some(256_265), None);
        assert_eq!(app.derivatives_chain.display_row(), 1, "median, no spot");

        app.on_ws(TickerEvent::Ticks(vec![{
            let mut value = Tick::default();
            value.instrument_token = 256_265;
            value.last_price = Some(100.0);
            value
        }]));
        app.on_event(AppEvent::Timer);
        assert_eq!(app.derivatives_chain.display_row(), 0, "recentred on ATM");
    }

    #[test]
    fn chain_click_selects_the_strike_and_focuses_the_leg_it_landed_on() {
        let mut app = test_app();
        app.set_pane(PaneId::DerivativesChain);
        app.set_chain_for_test(test_chain());
        render(&app, W, H);
        let band = |want: ui::ChainBand| {
            region_of(&app, |action| {
                matches!(
                    action,
                    ui::HitAction::Rows {
                        list: ui::HitList::Chain { band: got, .. },
                        ..
                    } if got == want
                )
            })
        };
        let calls = band(ui::ChainBand::Call).rect;
        let puts = band(ui::ChainBand::Put).rect;
        assert!(calls.right() <= puts.x, "the calls sit left of the puts");

        click(&mut app, W, H, puts.x + 1, puts.y + 2);
        assert!(
            !app.derivatives_chain.call_focus(),
            "clicking a put focuses the put leg"
        );
        assert_eq!(app.pane_row(PaneId::DerivativesChain), 2);

        click(&mut app, W, H, calls.x + 1, calls.y);
        assert!(
            app.derivatives_chain.call_focus(),
            "clicking a call focuses the call leg"
        );
        assert_eq!(app.pane_row(PaneId::DerivativesChain), 0);
    }

    #[tokio::test]
    async fn a_ladder_rebuild_retires_the_chain_row_targets() {
        use super::super::super::test_support::press_at;
        use crate::tui::data::DataEvent;
        use crate::tui::instruments::InstrumentStore;
        use std::sync::Arc;
        let option = |strike: f64, kind: &str, token: u32| {
            let mut inst = chain_inst(&format!("NIFTY{strike}{kind}"), "NIFTY", "NFO-OPT");
            inst.instrument_token = token;
            inst.instrument_type = kind.into();
            inst.strike = Some(strike);
            inst.expiry = Some("2099-12-30".into());
            inst
        };
        let mut app = test_app();
        app.set_pane(PaneId::DerivativesChain);
        app.set_chain_for_test(test_chain());
        app.set_selection(4);
        render(&app, W, H);
        let calls = region_of(&app, |action| {
            matches!(
                action,
                ui::HitAction::Rows {
                    list: ui::HitList::Chain {
                        band: ui::ChainBand::Call,
                        ..
                    },
                    ..
                }
            )
        })
        .rect;

        let master = [100.0, 200.0, 300.0]
            .into_iter()
            .zip(0u32..)
            .flat_map(|(strike, i)| [option(strike, "CE", 10 + i), option(strike, "PE", 20 + i)])
            .collect();
        app.on_data(DataEvent::Instruments(Ok(Arc::new(InstrumentStore::new(
            master,
        )))));
        assert_eq!(
            app.derivatives_chain.chain().map(|chain| chain.rows.len()),
            Some(3)
        );
        let selected = app.pane_row(PaneId::DerivativesChain);
        press_at(&mut app, calls.x + 1, calls.y);
        assert_eq!(
            app.pane_row(PaneId::DerivativesChain),
            selected,
            "the click was aimed at strike 24000, which is gone"
        );

        render(&app, W, H);
        app.on_ws(TickerEvent::Ticks(vec![{
            let mut value = Tick::default();
            value.instrument_token = 10;
            value.last_price = Some(5.0);
            value
        }]));
        press_at(&mut app, calls.x + 1, calls.y);
        assert_eq!(app.pane_row(PaneId::DerivativesChain), 0);
    }

    #[test]
    fn chain_click_on_a_strike_selects_without_changing_the_leg() {
        let mut app = test_app();
        app.set_pane(PaneId::DerivativesChain);
        app.set_chain_for_test(test_chain());
        app.derivatives_chain.set_call_focus(true);
        render(&app, W, H);
        let strike = region_of(&app, |action| {
            matches!(
                action,
                ui::HitAction::Rows {
                    list: ui::HitList::Chain {
                        band: ui::ChainBand::Strike,
                        ..
                    },
                    ..
                }
            )
        });
        click(&mut app, W, H, strike.rect.x, strike.rect.y + 1);
        assert!(app.derivatives_chain.call_focus());
        assert_eq!(app.pane_row(PaneId::DerivativesChain), 1);
    }

    #[test]
    fn a_click_below_the_last_strike_only_focuses_the_chain() {
        let mut app = test_app();
        app.set_workspace(Preset::Derivatives);
        app.set_chain_for_test(test_chain());
        app.focus_pane(PaneId::DerivativesChain);
        app.set_selection(1);
        let put = region_of_band(&app, ui::ChainBand::Put);
        assert_eq!(usize::from(put.height), test_chain().rows.len());
        let text = super::super::super::test_support::screen(&app, W, H);
        assert!(!text.contains(", spot"), "{text}");

        let other = *Preset::Derivatives
            .panes()
            .iter()
            .find(|pane| **pane != PaneId::DerivativesChain)
            .expect("a second pane");
        app.focus_pane(other);
        click(&mut app, W, H, put.x + 1, put.bottom());
        assert_eq!(app.focused_pane(), PaneId::DerivativesChain);
        assert!(app.derivatives_chain.call_focus(), "still on the calls");
        assert_eq!(app.pane_row(PaneId::DerivativesChain), 1);
    }

    fn region_of_band(app: &App, want: ui::ChainBand) -> ratatui::layout::Rect {
        render(app, W, H);
        region_of(app, |action| {
            matches!(
                action,
                ui::HitAction::Rows {
                    list: ui::HitList::Chain { band, .. },
                    ..
                } if band == want
            )
        })
        .rect
    }

    #[test]
    fn chain_a_sets_an_alert_on_the_focused_leg() {
        for (call_focus, tradingsymbol, token) in [
            (true, "NIFTY24100CE", 1001_u32),
            (false, "NIFTY24100PE", 2001),
        ] {
            let mut app = test_app();
            app.set_pane(PaneId::DerivativesChain);
            app.set_chain_for_test(test_chain());
            app.derivatives_chain.select(1);
            app.derivatives_chain.set_call_focus(call_focus);

            app.on_key(char_key('a'));
            let Some(Modal::Alert(state)) = app.modals.last() else {
                panic!("a must open the alert form for the focused leg");
            };
            assert_eq!(state.tradingsymbol, tradingsymbol, "{call_focus}");
            assert_eq!(state.exchange, "NFO", "{call_focus}");
            assert_eq!(state.instrument_token, token, "{call_focus}");
            assert!(!state.is_edit(), "a creates, it does not edit");
        }
    }

    #[test]
    fn chain_footer_hint_sets_an_alert_on_the_focused_leg() {
        let mut app = test_app();
        app.set_pane(PaneId::DerivativesChain);
        app.set_chain_for_test(test_chain());
        app.derivatives_chain.select(0);
        app.derivatives_chain.set_call_focus(false);

        let x = text_at(&app, W, H, H - 1, "a:alert");
        click(&mut app, W, H, x, H - 1);
        let Some(Modal::Alert(state)) = app.modals.last() else {
            panic!("`a:alert` must open the alert form");
        };
        assert_eq!(state.tradingsymbol, "NIFTY24000PE");
    }

    #[test]
    fn chain_a_reports_a_strike_with_no_leg_on_the_focused_side() {
        let mut app = test_app();
        app.set_pane(PaneId::DerivativesChain);
        let mut chain = test_chain();
        chain.rows[0].put = None;
        app.set_chain_for_test(chain);
        app.derivatives_chain.select(0);
        app.derivatives_chain.set_call_focus(false);

        app.on_key(char_key('a'));
        assert!(app.modals.is_empty(), "no leg, no form");
        assert!(
            app.visible_toast()
                .is_some_and(|toast| toast.text.contains("no put")),
            "the missing side is named"
        );
    }

    #[test]
    fn underlying_of_derives_from_row_kind() {
        let opt = chain_inst("INFY26JUL1600CE", "INFY", "NFO-OPT");
        assert_eq!(
            underlying_of(&opt),
            ("INFY".to_string(), Some("NFO".to_string()))
        );
        let fut = chain_inst("INFY26JULFUT", "INFY", "NFO-FUT");
        assert_eq!(
            underlying_of(&fut),
            ("INFY".to_string(), Some("NFO".to_string()))
        );

        let eq = chain_inst("INFY", "INFOSYS LTD", "NSE");
        assert_eq!(underlying_of(&eq), ("INFY".to_string(), None));

        let bare = chain_inst("WEIRDFUT", "", "NFO-FUT");
        assert_eq!(underlying_of(&bare), ("WEIRDFUT".to_string(), None));
    }

    #[tokio::test]
    async fn a_leg_chart_works_without_the_chain_beside_it() {
        use crate::tui::workspace::{Custom, Slot, Tree, WorkspaceId};
        let mut app = test_app();
        app.derivatives_chain
            .install(test_chain(), Some(256_265), None);
        let tree = Tree::Pane(PaneId::DerivativesLeg);
        app.workspaces
            .set_custom(Slot::ALL[0], Custom::new("Leg".into(), tree));
        app.switch_workspace(WorkspaceId::Custom(Slot::ALL[0]));
        assert!(app.desired_subscriptions().contains_key(&256_265));
        app.on_ws(TickerEvent::Ticks(vec![ltp_tick(256_265, 24_012.35)]));
        app.recenter_chain();
        assert!(app.derivatives_leg.token().is_some());
    }

    #[tokio::test]
    async fn the_chain_at_its_smallest_shows_the_strike_its_keys_act_on() {
        use crate::tui::workspace::{Custom, Slot, Tree, WorkspaceId};
        let mut app = priced_workspace();
        let tree = Tree::Pane(PaneId::DerivativesChain);
        app.workspaces
            .set_custom(Slot::ALL[0], Custom::new("Chain".into(), tree));
        app.switch_workspace(WorkspaceId::Custom(Slot::ALL[0]));
        let (width, height) = PaneId::DerivativesChain.minimum();
        let text = screen(&app, width, height + 2);
        assert!(text.contains("24000") || text.contains("24,000"), "{text}");
    }
}
