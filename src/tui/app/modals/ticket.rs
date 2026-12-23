use super::super::{App, Modal};
use crate::tui::data;
use crate::tui::event::WsState;
use crate::tui::form::ControlIntent;
use crate::tui::ticket::{GttSeed, TicketState, build_confirm, gtt_default_trigger_percent};
use crossterm::event::{KeyCode, KeyEvent};

impl App {
    pub(in crate::tui::app) fn choice_intent(code: KeyCode) -> Option<ControlIntent> {
        match code {
            KeyCode::Left | KeyCode::Char('h') => Some(ControlIntent::Previous),
            KeyCode::Right | KeyCode::Char('l' | ' ') => Some(ControlIntent::Next),
            _ => None,
        }
    }

    pub(super) fn ticket_ltp(&self, ticket: &TicketState) -> Option<f64> {
        if ticket.is_gtt()
            && (self.ws_state != WsState::Connected
                || self.stale_ltps.contains(&ticket.instrument_token))
        {
            return None;
        }
        self.live_ltp(ticket.instrument_token)
    }

    pub(in crate::tui::app) fn gtt_seed(&self, state: &TicketState) -> GttSeed {
        GttSeed {
            ltp: self.live_ltp(state.instrument_token),
            percent: gtt_default_trigger_percent(self.contract_segment(state.instrument_token)),
        }
    }

    pub(in crate::tui::app) fn key_ticket(&mut self, key: KeyEvent, mut state: Box<TicketState>) {
        match key.code {
            KeyCode::Esc => return,
            KeyCode::Enter => {
                if state.is_gtt() && self.auth_expired() {
                    self.modals.push(Modal::Ticket(state));
                    return;
                }
                let ltp = self.ticket_ltp(&state);
                self.preview_seq = self.preview_seq.wrapping_add(1);
                let seq = self.preview_seq;
                match build_confirm(&state, ltp, seq) {
                    Ok(confirm) => {
                        state.issue = None;
                        if let Some(request) = confirm.preview_request.clone() {
                            data::spawn_margin_preview(
                                self.client.clone(),
                                self.events_tx.clone(),
                                seq,
                                request,
                            );
                        }
                        self.modals.push(Modal::Ticket(state));
                        self.modals.push(Modal::Confirm(Box::new(confirm)));
                    }
                    Err(issue) => {
                        state.show_issue(issue);
                        self.modals.push(Modal::Ticket(state));
                    }
                }
                return;
            }

            KeyCode::Tab => state.move_focus(1),
            KeyCode::BackTab => state.move_focus(-1),
            KeyCode::PageUp => state.viewport.page(-1),
            KeyCode::PageDown => state.viewport.page(1),
            KeyCode::Up | KeyCode::Down => {
                let dir: i8 = if key.code == KeyCode::Up { 1 } else { -1 };
                let ltp = self.live_ltp(state.instrument_token).unwrap_or(0.0);
                let field = state.focused();
                state.step(field, dir, ltp);
            }
            code => {
                let field = state.focused();
                match Self::choice_intent(code) {
                    Some(intent) if field.is_choice() => {
                        let seed = self.gtt_seed(&state);
                        state.select(field, intent, seed);
                    }
                    _ => state.edit(field, code),
                }
            }
        }
        self.modals.push(Modal::Ticket(state));
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::test_support::{
        H, W, char_key, char_key_code, edit_ticket, holding, ltp_tick, master_inst,
        open_and_review, open_ticket_state, position, render, sample_order, set_non_default_fields,
        test_app,
    };
    use super::super::super::{App, ExecItem, Modal, PRODUCTS, Side, segment_class};
    use crate::instruments::{OptionLeg, OptionRow};
    use crate::tui::data::{DataEvent, Order};
    use crate::tui::instruments::{InstrumentStore, OptionChain};
    use crate::tui::marketwatch::{State as WatchState, WatchItem};
    use crate::tui::ticket::{ModifyTarget, TicketField, TicketState, build_confirm, wire_form};
    use crate::tui::workspace::PaneId;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use kiteconnect::OrderType;
    use std::sync::Arc;

    #[tokio::test]
    async fn ticket_prefs_written_only_on_confirm_not_on_esc() {
        let mut app = test_app();
        open_and_review(&mut app, "NSE", "INFY", 1, set_non_default_fields);
        app.on_key(char_key_code(KeyCode::Esc));
        assert!(
            app.ticket_prefs.is_empty(),
            "Esc must never write ticket prefs"
        );

        open_and_review(&mut app, "NSE", "INFY", 1, set_non_default_fields);
        app.on_key(char_key_code(KeyCode::Char('y')));
        assert!(
            app.ticket_prefs.contains_key(&segment_class("NSE")),
            "y must write ticket prefs"
        );
    }

    #[tokio::test]
    async fn ticket_prefs_written_on_enter_confirm_too() {
        let mut app = test_app();
        open_and_review(&mut app, "NSE", "INFY", 1, set_non_default_fields);
        app.on_key(char_key_code(KeyCode::Enter));
        assert!(app.ticket_prefs.contains_key(&segment_class("NSE")));
    }

    #[tokio::test]
    async fn ticket_prefs_restore_on_next_fresh_ticket_same_segment() {
        let mut app = test_app();
        open_and_review(&mut app, "NSE", "INFY", 1, set_non_default_fields);
        app.on_key(char_key_code(KeyCode::Char('y')));

        app.pending_action = false;

        app.open_ticket(Side::Buy, "NSE".to_string(), "TCS".to_string(), 2, 0, None);
        let Some(Modal::Ticket(state)) = app.modals.last() else {
            panic!("expected a ticket modal");
        };
        assert_eq!(
            state.product,
            PRODUCTS.iter().position(|p| *p == "MIS").unwrap()
        );
        assert!(state.autoslice);
        assert_eq!(state.order_type, OrderType::Market);
        assert_eq!(state.validity, 1);
    }

    fn fno_app(remember: bool) -> App {
        let mut app = test_app();
        app.remember_fno_quantity = remember;
        let contract = |symbol: &str, name: &str, token: u32, lot_size: u32| {
            let mut row = master_inst("NFO", "NFO-FUT", symbol, token);
            row.name = name.into();
            row.lot_size = lot_size;
            row
        };
        app.instruments = Some(Arc::new(InstrumentStore::new(vec![
            contract("NIFTY26DECFUT", "NIFTY", 1, 65),
            contract("NIFTY27JANFUT", "NIFTY", 2, 65),
            contract("NIFTY27FEBFUT", "NIFTY", 3, 50),
            contract("BANKNIFTY26DECFUT", "BANKNIFTY", 4, 30),
            master_inst("NSE", "NSE", "INFY", 5),
        ])));
        app
    }

    fn send_quantity(app: &mut App, exchange: &str, symbol: &str, token: u32, qty: &str) {
        open_and_review(app, exchange, symbol, token, |state| {
            state.qty = qty.to_string();
            state.price = "100.00".to_string();
        });
        app.on_key(char_key_code(KeyCode::Char('y')));
        app.pending_action = false;
        assert!(app.modals.is_empty(), "{symbol} {qty} was not sent");
    }

    fn seeded(app: &mut App, exchange: &str, token: u32, qty: i64) -> String {
        app.open_ticket(
            Side::Buy,
            exchange.to_string(),
            "ANY".to_string(),
            token,
            qty,
            None,
        );
        let Some(Modal::Ticket(state)) = app.modals.pop() else {
            panic!("expected a ticket modal");
        };
        state.qty
    }

    #[tokio::test]
    async fn a_sent_fno_quantity_seeds_the_same_underlying_only() {
        let mut app = fno_app(true);
        send_quantity(&mut app, "NFO", "NIFTY26DECFUT", 1, "195");
        send_quantity(&mut app, "NSE", "INFY", 5, "40");

        assert_eq!(seeded(&mut app, "NFO", 2, 0), "195", "next expiry");
        assert_eq!(
            seeded(&mut app, "NFO", 3, 0),
            "50",
            "195 is not a lot of 50"
        );
        assert_eq!(seeded(&mut app, "NFO", 4, 0), "30", "another underlying");
        assert_eq!(seeded(&mut app, "NSE", 5, 0), "1", "equity is not kept");
    }

    #[tokio::test]
    async fn exits_neither_use_nor_replace_the_kept_fno_quantity() {
        let mut app = fno_app(true);
        send_quantity(&mut app, "NFO", "NIFTY26DECFUT", 1, "130");
        assert_eq!(seeded(&mut app, "NFO", 1, 650), "650");

        app.open_ticket(
            Side::Sell,
            "NFO".to_string(),
            "NIFTY26DECFUT".to_string(),
            1,
            650,
            Some("NRML"),
        );
        edit_ticket(&mut app, |state| state.price = "100.00".to_string());
        app.on_key(char_key_code(KeyCode::Enter));
        render(&app, W, H);
        app.on_key(char_key_code(KeyCode::Char('y')));
        app.pending_action = false;
        assert!(app.modals.is_empty(), "the exit was not sent");

        assert_eq!(seeded(&mut app, "NFO", 1, 0), "130");
    }

    #[tokio::test]
    async fn fno_quantity_is_kept_only_when_enabled_and_sent() {
        let mut app = fno_app(false);
        send_quantity(&mut app, "NFO", "NIFTY26DECFUT", 1, "195");
        assert_eq!(seeded(&mut app, "NFO", 1, 0), "65", "off by default");

        let mut app = fno_app(true);
        open_and_review(&mut app, "NFO", "NIFTY26DECFUT", 1, |state| {
            state.qty = "195".to_string();
            state.price = "100.00".to_string();
        });
        app.on_key(char_key_code(KeyCode::Esc));
        app.on_key(char_key_code(KeyCode::Esc));
        assert!(app.modals.is_empty());
        assert_eq!(seeded(&mut app, "NFO", 1, 0), "65", "Esc keeps nothing");
    }

    #[tokio::test]
    async fn ticket_prefs_equity_does_not_leak_to_fno() {
        let mut app = test_app();
        open_and_review(&mut app, "NSE", "INFY", 1, set_non_default_fields);
        app.on_key(char_key_code(KeyCode::Char('y')));

        app.pending_action = false;

        app.open_ticket(
            Side::Buy,
            "NFO".to_string(),
            "NIFTY24JULFUT".to_string(),
            3,
            0,
            None,
        );
        let Some(Modal::Ticket(state)) = app.modals.last() else {
            panic!("expected a ticket modal");
        };
        assert_ne!(
            state.product,
            PRODUCTS.iter().position(|p| *p == "MIS").unwrap()
        );
        assert!(!state.autoslice);
        assert_eq!(state.order_type, OrderType::Limit);
        assert_eq!(state.validity, 0);
    }

    const STRIKES: [(&str, u32); 2] = [("NIFTY26DEC27000CE", 11), ("NIFTY26DEC27050CE", 12)];

    /// Both strikes in the master, the watchlist and the Option Chain.
    fn strikes_app() -> App {
        let mut app = test_app();
        app.remember_fno_quantity = true;
        app.instruments = Some(Arc::new(InstrumentStore::new(
            STRIKES
                .iter()
                .map(|&(symbol, token)| {
                    let mut row = master_inst("NFO", "NFO-OPT", symbol, token);
                    row.name = "NIFTY".into();
                    row.lot_size = 65;
                    row
                })
                .collect(),
        )));
        app.set_watch_for_test(WatchState::test_loaded(
            STRIKES
                .iter()
                .map(|&(symbol, token)| WatchItem {
                    tradingsymbol: symbol.into(),
                    exchange: "NFO".into(),
                    instrument_token: token,
                    ..Default::default()
                })
                .collect(),
        ));
        app.set_chain_for_test(OptionChain {
            underlying: "NIFTY".into(),
            expiries: vec!["2026-12-29".into()],
            expiry: Some("2026-12-29".into()),
            rows: STRIKES
                .iter()
                .zip([27000.0, 27050.0])
                .map(|(&(symbol, token), strike)| OptionRow {
                    strike,
                    call: Some(OptionLeg {
                        instrument_token: token,
                        tradingsymbol: symbol.into(),
                        exchange: "NFO".into(),
                        lot_size: 65,
                        tick_size: 0.05,
                    }),
                    put: None,
                })
                .collect(),
        });
        app
    }

    fn buy_from_watch(app: &mut App, strike: usize) {
        app.set_pane(PaneId::TradingWatch);
        app.watch_pane.select(strike, &app.watch);
        app.on_key(char_key('b'));
    }

    fn buy_from_chain(app: &mut App, strike: usize) {
        app.set_pane(PaneId::DerivativesChain);
        app.derivatives_chain.set_call_focus(true);
        app.derivatives_chain.select(strike);
        app.on_key(char_key('b'));
    }

    fn buy_from_palette(app: &mut App, strike: usize, qty: Option<u32>) {
        let instrument = app
            .instruments
            .as_ref()
            .and_then(|store| store.by_token(STRIKES[strike].1))
            .cloned()
            .expect("the strike is in the master");
        app.exec_palette(ExecItem::Order {
            side: Side::Buy,
            instrument,
            qty,
            price: None,
        });
    }

    fn product(label: &str) -> usize {
        PRODUCTS.iter().position(|p| *p == label).unwrap()
    }

    fn send_ticket(app: &mut App, mutate: impl FnOnce(&mut TicketState)) {
        edit_ticket(app, mutate);
        app.on_key(char_key_code(KeyCode::Enter));
        render(app, W, H);
        app.on_key(char_key('y'));
        assert!(app.pending_action, "the order was not sent");
        app.pending_action = false;
    }

    fn mis_market(state: &mut TicketState) {
        state.product = product("MIS");
        state.order_type = OrderType::Market;
    }

    fn fields(app: &App) -> (&str, &str, OrderType, &str) {
        let state = open_ticket_state(app);
        (
            state.tradingsymbol.as_str(),
            PRODUCTS[state.product],
            state.order_type,
            state.qty.as_str(),
        )
    }

    #[tokio::test]
    async fn the_next_strike_from_watch_reuses_what_was_sent() {
        let mut app = strikes_app();
        buy_from_watch(&mut app, 0);
        send_ticket(&mut app, |state| {
            mis_market(state);
            state.qty = "195".to_string();
        });
        buy_from_watch(&mut app, 1);
        assert_eq!(
            fields(&app),
            ("NIFTY26DEC27050CE", "MIS", OrderType::Market, "195")
        );
    }

    #[tokio::test]
    async fn the_next_strike_from_the_option_chain_reuses_what_was_sent() {
        let mut app = strikes_app();
        buy_from_chain(&mut app, 0);
        send_ticket(&mut app, |state| {
            mis_market(state);
            state.qty = "195".to_string();
        });
        buy_from_chain(&mut app, 1);
        assert_eq!(
            fields(&app),
            ("NIFTY26DEC27050CE", "MIS", OrderType::Market, "195")
        );
    }

    #[tokio::test]
    async fn the_next_strike_from_the_palette_reuses_what_was_sent() {
        let mut app = strikes_app();
        buy_from_palette(&mut app, 0, None);
        send_ticket(&mut app, |state| {
            mis_market(state);
            state.qty = "195".to_string();
        });
        buy_from_palette(&mut app, 1, None);
        assert_eq!(
            fields(&app),
            ("NIFTY26DEC27050CE", "MIS", OrderType::Market, "195")
        );
    }

    #[tokio::test]
    async fn a_quantity_typed_in_the_palette_is_used_and_then_reused() {
        let mut app = strikes_app();
        buy_from_watch(&mut app, 0);
        send_ticket(&mut app, |state| {
            mis_market(state);
            state.qty = "195".to_string();
        });
        buy_from_palette(&mut app, 0, Some(130));
        assert_eq!(open_ticket_state(&app).qty, "130");
        send_ticket(&mut app, |_| {});
        buy_from_watch(&mut app, 1);
        assert_eq!(open_ticket_state(&app).qty, "130");
    }

    #[tokio::test]
    async fn the_ticket_after_an_sl_order_is_limit_with_the_sent_product() {
        for sent in [OrderType::Sl, OrderType::SlM] {
            let mut app = strikes_app();
            buy_from_chain(&mut app, 0);
            send_ticket(&mut app, |state| {
                state.product = product("MIS");
                state.order_type = sent;
                state.price = "100.00".to_string();
                state.trigger = "99.00".to_string();
            });
            buy_from_chain(&mut app, 1);
            assert_eq!(
                fields(&app),
                ("NIFTY26DEC27050CE", "MIS", OrderType::Limit, "65"),
                "after {sent}"
            );
        }
    }

    #[tokio::test]
    async fn default_product_applies_to_the_option_chain_until_an_order_is_sent() {
        let mut app = strikes_app();
        buy_from_chain(&mut app, 0);
        assert_eq!(PRODUCTS[open_ticket_state(&app).product], "NRML");
        app.modals.clear();

        app.default_product = Some(product("MIS"));
        buy_from_chain(&mut app, 0);
        assert_eq!(PRODUCTS[open_ticket_state(&app).product], "MIS");
        send_ticket(&mut app, |state| {
            state.product = product("NRML");
            state.order_type = OrderType::Market;
        });
        buy_from_chain(&mut app, 1);
        assert_eq!(PRODUCTS[open_ticket_state(&app).product], "NRML");
    }

    #[tokio::test]
    async fn position_tickets_keep_the_position_product_over_the_sent_one() {
        for (sent, held) in [("MIS", "NRML"), ("NRML", "MIS")] {
            for key in ['b', 's', 'x'] {
                let mut app = strikes_app();
                buy_from_chain(&mut app, 0);
                send_ticket(&mut app, |state| {
                    state.product = product(sent);
                    state.order_type = OrderType::Market;
                });
                app.on_data(DataEvent::Positions(Ok({
                    let mut book = crate::tui::data::test_models::positions();
                    let mut row = position(STRIKES[0].0, STRIKES[0].1, 650, 0.0, 100.0, 100.0);
                    row.exchange = "NFO".into();
                    row.product = held.into();
                    book.net = vec![row];
                    book
                })));
                app.set_pane(PaneId::PortfolioPositions);
                app.on_key(char_key(key));
                let state = open_ticket_state(&app);
                assert_eq!(PRODUCTS[state.product], held, "{key} after {sent}");
                assert_eq!(state.qty, "650", "{key} after {sent}");
            }
        }
    }

    #[tokio::test]
    async fn a_holding_sells_as_cnc_after_an_mis_order() {
        let mut app = test_app();
        open_and_review(&mut app, "NSE", "INFY", 1, set_non_default_fields);
        app.on_key(char_key('y'));
        app.pending_action = false;
        app.holdings = Some(vec![holding("INFY", 1, 100.0, 110.0, 100.0, 7)]);
        app.set_pane(PaneId::PortfolioHoldings);
        app.on_key(char_key('s'));
        let state = open_ticket_state(&app);
        assert_eq!(PRODUCTS[state.product], "CNC");
        assert_eq!(state.qty, "7");
    }

    #[tokio::test]
    async fn ticket_prefs_fno_does_not_leak_to_equity() {
        let mut app = strikes_app();
        buy_from_chain(&mut app, 0);
        send_ticket(&mut app, mis_market);
        app.open_ticket(Side::Buy, "NSE".into(), "INFY".into(), 5, 0, None);
        assert_eq!(fields(&app), ("INFY", "CNC", OrderType::Limit, "1"));
    }

    #[tokio::test]
    async fn ticket_prefs_explicit_product_wins_over_remembered() {
        let mut app = test_app();
        open_and_review(&mut app, "NSE", "INFY", 1, set_non_default_fields);
        app.on_key(char_key_code(KeyCode::Char('y')));

        app.pending_action = false;

        app.open_ticket(
            Side::Sell,
            "NSE".to_string(),
            "TCS".to_string(),
            2,
            0,
            Some("CNC"),
        );
        let Some(Modal::Ticket(state)) = app.modals.last() else {
            panic!("expected a ticket modal");
        };
        assert_eq!(
            state.product,
            PRODUCTS.iter().position(|p| *p == "CNC").unwrap()
        );
    }

    #[tokio::test]
    async fn ticket_prefs_modify_ticket_ignores_remembered_prefs() {
        let mut app = test_app();
        open_and_review(&mut app, "NSE", "INFY", 1, set_non_default_fields);
        app.on_key(char_key_code(KeyCode::Char('y')));

        app.pending_action = false;

        let order = sample_order("OPEN");
        app.instruments = Some(Arc::new(InstrumentStore::new(vec![master_inst(
            "NSE",
            "NSE",
            "INFY",
            order.instrument_token,
        )])));
        app.open_modify_ticket(&order);
        let Some(Modal::Ticket(state)) = app.modals.last() else {
            panic!("expected a ticket modal");
        };
        assert_eq!(
            state.modify.as_ref().unwrap().product,
            order.product,
            "modify must keep the order's own product, not the remembered MIS"
        );
        assert!(!state.autoslice, "modify never carries autoslice");
    }

    #[test]
    fn ticket_prefs_confirm_state_none_for_modify_and_gtt() {
        let mut app = test_app();
        app.open_ticket(Side::Buy, "NSE".to_string(), "INFY".to_string(), 1, 0, None);
        edit_ticket(&mut app, |state| {
            state.order_type = OrderType::Market;
            state.modify = Some(ModifyTarget {
                parent_order_id: None,
                order_id: "OID1".to_string(),
                variety: "regular".to_string(),
                quantity_editable: true,
                order_type: OrderType::Limit,
                product: "CNC".to_string(),
                validity: "DAY".to_string(),
            });
        });
        app.on_key(char_key_code(KeyCode::Enter));
        let Some(Modal::Confirm(state)) = app.modals.last() else {
            panic!("expected a confirm modal");
        };
        assert!(state.ticket_prefs.is_none());
        app.modals.clear();

        app.open_gtt_ticket(
            Side::Buy,
            "NSE".to_string(),
            "INFY".to_string(),
            1,
            0,
            None,
            Some(1500.0),
            Some(1490.0),
            None,
        );
        app.on_ws(kiteconnect::ticker::TickerEvent::Connected);
        app.on_ws(kiteconnect::ticker::TickerEvent::Ticks(vec![ltp_tick(
            1, 1500.0,
        )]));
        app.on_key(char_key_code(KeyCode::Enter));
        let Some(Modal::Confirm(state)) = app.modals.last() else {
            panic!("expected a confirm modal");
        };
        assert!(state.ticket_prefs.is_none());
    }

    #[test]
    fn variety_selection_uses_automatic_amo_and_preserves_product() {
        let mut app = test_app();
        app.open_ticket(
            Side::Buy,
            "NSE".to_string(),
            "INFY".to_string(),
            1,
            1,
            Some("MTF"),
        );
        let Some(Modal::Ticket(mut ticket)) = app.modals.pop() else {
            panic!("expected ticket");
        };
        ticket.focus = TicketField::Variety;
        app.key_ticket(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE), ticket);
        let Some(Modal::Ticket(ticket)) = app.modals.last() else {
            panic!("expected ticket");
        };
        assert_eq!(ticket.active_variety(), "iceberg");
        assert_eq!(PRODUCTS[ticket.product], "MTF");
        assert!(ticket.issue.is_none());
    }

    fn cds_app() -> App {
        let mut app = test_app();
        let mut future = master_inst("CDS", "CDS-FUT", "USDINR26SEPFUT", 7001);
        future.tick_size = 0.0025;
        app.instruments = Some(Arc::new(InstrumentStore::new(vec![future])));
        app
    }

    fn cds_order() -> Order {
        {
            let mut row = sample_order("TRIGGER PENDING");
            row.exchange = "CDS".into();
            row.tradingsymbol = "USDINR26SEPFUT".into();
            row.instrument_token = 7001;
            row.order_type = "SL".into();
            row.product = "NRML".into();
            row.price = 83.1275;
            row.trigger_price = 83.1225;
            row
        }
    }

    #[test]
    fn an_untouched_cds_modify_sends_back_the_exact_price_and_trigger() {
        let mut app = cds_app();
        app.open_modify_ticket(&cds_order());
        let Some(Modal::Ticket(state)) = app.modals.last() else {
            panic!("expected a ticket modal");
        };
        assert_eq!(state.price, "83.1275");
        assert_eq!(state.trigger, "83.1225");

        let confirm = build_confirm(state, None, 0).expect("the untouched modify is valid");
        assert_eq!(
            wire_form(&confirm.action),
            [
                ("order_type", "SL"),
                ("price", "83.1275"),
                ("quantity", "1"),
                ("trigger_price", "83.1225"),
            ]
            .map(|(key, value)| (key.to_string(), value.to_string()))
        );
    }

    #[test]
    fn a_cds_gtt_modify_seeds_the_exact_price_and_trigger() {
        let mut app = cds_app();
        app.open_gtt_ticket(
            Side::Sell,
            "CDS".to_string(),
            "USDINR26SEPFUT".to_string(),
            7001,
            1,
            Some("NRML"),
            Some(83.1275),
            Some(83.1225),
            Some(5),
        );
        let Some(Modal::Ticket(state)) = app.modals.last() else {
            panic!("expected a ticket modal");
        };
        assert_eq!(state.price, "83.1275");
        assert_eq!(state.trigger, "83.1225");
    }
}
