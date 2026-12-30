use super::super::panes::gtt::gtt_edit_refusal;
use super::super::panes::holdings::{holding_key, holding_sell_quantity};
use super::super::panes::positions::position_key;
use super::super::{App, Modal, PRODUCTS};
use super::ticket_seed::known_order_type;
use crate::tui::data::{self, Holding};
use crate::tui::form::{ControlIntent, FormIssue};
use crate::tui::ticket::{
    ClosingRow, GttSeed, PendingAction, SeenOrder, TicketIssue, TicketKind, TicketReview,
    TicketState, build_confirm_as, gtt_default_trigger_percent, gtt_terms, refresh_modify_quantity,
    require_above_fill,
};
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
        if ticket.is_gtt() && !self.ltp_is_live(ticket.instrument_token) {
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

    /// Compares a ticket with the order it changes, or with what it closes, as
    /// the last refresh left them. Its entries come from there, so once that has
    /// moved the ticket has to be read again before it can be sent.
    pub(super) fn ticket_source_unchanged(&self, state: &mut TicketState) -> bool {
        let Err(issue) = self.check_ticket_source(state) else {
            return true;
        };
        state.show_issue(issue);
        state.viewport.mark_unread();
        false
    }

    fn check_ticket_source(&self, state: &mut TicketState) -> Result<(), TicketIssue> {
        self.check_modified_order(state)?;
        self.check_modified_gtt(state)?;
        require_above_fill(state)?;
        self.check_closed_row(state)
    }

    fn check_modified_order(&self, state: &mut TicketState) -> Result<(), TicketIssue> {
        let (Some(target), Some(orders)) = (&mut state.modify, &self.orders) else {
            return Ok(());
        };
        let Some(order) = orders
            .iter()
            .find(|order| order.order_id == target.order_id)
        else {
            return Err(FormIssue::general(
                "the order is not in the order book now. Review again after the next refresh",
            ));
        };
        if !data::order_is_open(order) {
            return Err(FormIssue::general(format!(
                "the order is {} now, so it cannot be modified",
                order.status
            )));
        }
        let now = SeenOrder::of(order);
        let terms = now.terms();
        let changed = terms != target.seen.terms();
        target.seen = now;
        if !changed {
            return Ok(());
        }
        target.order_type = known_order_type(order);
        if !target.quantity_editable {
            state.qty = order.quantity.to_string();
        }
        Err(FormIssue::general(format!(
            "the order is {terms} now. Check your entries and review again"
        )))
    }

    fn check_modified_gtt(&self, state: &mut TicketState) -> Result<(), TicketIssue> {
        let (
            TicketKind::Gtt {
                modify: Some(target),
            },
            Some(gtts),
        ) = (&mut state.kind, &self.gtts)
        else {
            return Ok(());
        };
        let Some(gtt) = gtts.iter().find(|gtt| gtt.id == target.id) else {
            return Err(FormIssue::general(
                "the GTT is not on your account now. Review again after the next refresh",
            ));
        };
        if gtt.condition.exchange != state.exchange
            || gtt.condition.tradingsymbol != state.tradingsymbol
        {
            return Err(FormIssue::general(format!(
                "the GTT is for {}:{} now. Close this ticket and open it again",
                gtt.condition.exchange, gtt.condition.tradingsymbol
            )));
        }
        if gtt.status != "active" {
            return Err(FormIssue::general(format!(
                "the GTT is {} now, so it cannot be modified",
                gtt.status
            )));
        }
        if let Some(refusal) = gtt_edit_refusal(gtt) {
            return Err(FormIssue::general(refusal));
        }
        let terms = gtt_terms(gtt);
        if terms == target.seen {
            return Ok(());
        }
        let issue = format!("the GTT is {terms} now. Check your entries and review again");
        target.seen = terms;
        Err(FormIssue::general(issue))
    }

    fn check_closed_row(&self, state: &mut TicketState) -> Result<(), TicketIssue> {
        let side = state.side;
        let product = PRODUCTS[state.product];
        let Some(closing) = state
            .closing
            .as_mut()
            .filter(|closing| closing.side == side)
        else {
            return Ok(());
        };
        // Another product than the row's does not touch it.
        let (name, seen, now) = match &mut closing.row {
            ClosingRow::Position { key, quantity } if key.product == product => (
                "position",
                quantity,
                self.positions.as_ref().map(|positions| {
                    let row = positions.net.iter().find(|row| position_key(row) == *key);
                    row.map_or(0, |row| row.quantity)
                }),
            ),
            ClosingRow::Holding {
                key,
                free,
                pledged,
                mtf,
            } if matches!(product, "CNC" | "MTF") => {
                let now = |quantity: fn(&Holding) -> i64| {
                    let holdings = self.holdings.as_ref()?;
                    let row = holdings.iter().find(|row| holding_key(row) == *key);
                    Some(row.map_or(0, quantity))
                };
                let free_now = now(|row| holding_sell_quantity(row, false));
                let pledged_now = now(|row| row.collateral_quantity);
                if product == "MTF" {
                    ("holding", mtf, now(|row| holding_sell_quantity(row, true)))
                } else if free_now.is_some_and(|now| now != *free) {
                    *pledged = pledged_now.unwrap_or(*pledged);
                    ("holding", free, free_now)
                } else {
                    ("pledged part of the holding", pledged, pledged_now)
                }
            }
            ClosingRow::Auction { number, quantity } => (
                "auction holding",
                quantity,
                self.auctions.as_ref().map(|auctions| {
                    let row = auctions.iter().find(|row| {
                        row.auction_number == *number
                            && row.exchange == state.exchange
                            && row.tradingsymbol == state.tradingsymbol
                    });
                    row.map_or(0, |row| row.quantity)
                }),
            ),
            _ => return Ok(()),
        };
        let before = *seen;
        let Some(now) = now.filter(|now| *now != before) else {
            return Ok(());
        };
        *seen = now;
        Err(FormIssue::general(format!(
            "the {name} went from {before} to {now}. Check the quantity and review again"
        )))
    }

    /// Shows new fills in the review of a modify that is open.
    pub(in crate::tui::app) fn refresh_modify_review(&mut self) {
        let [.., Modal::Ticket(ticket), Modal::Confirm(review)] = self.modals.as_mut_slice() else {
            return;
        };
        if let PendingAction::Modify { order_id, .. } = &review.action
            && let Some(target) = &mut ticket.modify
            && let Some(order) = self
                .orders
                .iter()
                .flatten()
                .find(|order| order.order_id == *order_id)
        {
            target.seen.filled = SeenOrder::of(order).filled;
            refresh_modify_quantity(review, &ticket.qty, target.seen.filled);
        }
    }

    /// Opens the review of a ticket on top of it, or says in the ticket why not.
    pub(in crate::tui::app) fn review_ticket(
        &mut self,
        mut state: Box<TicketState>,
        review: TicketReview,
    ) {
        if (state.is_gtt() && self.auth_expired()) || !self.ticket_source_unchanged(&mut state) {
            self.modals.push(Modal::Ticket(state));
            return;
        }
        let ltp = self.ticket_ltp(&state);
        self.preview_seq = self.preview_seq.wrapping_add(1);
        let seq = self.preview_seq;
        match build_confirm_as(&state, ltp, seq, review) {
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
    }

    pub(in crate::tui::app) fn key_ticket(&mut self, key: KeyEvent, mut state: Box<TicketState>) {
        match key.code {
            KeyCode::Esc => return,
            _ if state.viewport.unread() => {}
            KeyCode::Enter => {
                self.review_ticket(state, TicketReview::AsSet);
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
        H, W, char_key, char_key_code, edit_ticket, holding, listed_app, ltp_tick, master_inst,
        open_and_review, open_ticket_state, position, render, sample_order, screen,
        set_non_default_fields, test_app,
    };
    use super::super::super::{App, ExecItem, Modal, ORDER_TYPES, PRODUCTS, Side, segment_class};
    use crate::instruments::{OptionLeg, OptionRow};
    use crate::tui::data::{DataEvent, Order};
    use crate::tui::form::ControlIntent;
    use crate::tui::instruments::{InstrumentStore, OptionChain};
    use crate::tui::marketwatch::{State as WatchState, WatchItem};
    use crate::tui::ticket::{
        GttSeed, ModifyTarget, SeenOrder, TicketField, TicketState, build_confirm,
        ticket_varieties, wire_form,
    };
    use crate::tui::workspace::PaneId;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use kiteconnect::OrderType;
    use std::sync::Arc;

    #[tokio::test]
    async fn ticket_prefs_written_only_on_confirm_not_on_esc() {
        let mut app = listed_app();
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
        let mut app = listed_app();
        open_and_review(&mut app, "NSE", "INFY", 1, set_non_default_fields);
        app.on_key(char_key_code(KeyCode::Enter));
        assert!(app.ticket_prefs.contains_key(&segment_class("NSE")));
    }

    #[tokio::test]
    async fn ticket_prefs_restore_on_next_fresh_ticket_same_segment() {
        let mut app = listed_app();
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

    #[tokio::test]
    async fn a_sent_cover_order_leaves_the_next_ticket_as_it_was() {
        let mut app = listed_app();
        app.open_ticket(Side::Buy, "NSE".to_string(), "INFY".to_string(), 1, 0, None);
        edit_ticket(&mut app, |state| {
            state.product = PRODUCTS.iter().position(|p| *p == "CNC").unwrap();
            state.validity = 1;
            state.autoslice = true;
            state.order_type = OrderType::Market;
            let co = ticket_varieties("NSE")
                .iter()
                .position(|variety| *variety == "co")
                .unwrap();
            let seed = GttSeed {
                ltp: None,
                percent: 0.0,
            };
            state.select(TicketField::Variety, ControlIntent::Option(co), seed);
            assert_eq!(PRODUCTS[state.product], "MIS");
            let limit = ORDER_TYPES
                .iter()
                .position(|kind| *kind == OrderType::Limit)
                .unwrap();
            state.select(TicketField::OrderType, ControlIntent::Option(limit), seed);
            state.price = "1500.00".to_string();
            state.trigger = "1490.00".to_string();
        });
        app.on_key(char_key_code(KeyCode::Enter));
        render(&app, W, H);
        app.on_key(char_key_code(KeyCode::Char('y')));
        assert!(app.pending_action, "the cover order was not sent");
        app.pending_action = false;

        app.open_ticket(Side::Buy, "NSE".to_string(), "TCS".to_string(), 2, 0, None);
        let Some(Modal::Ticket(state)) = app.modals.last() else {
            panic!("expected a ticket modal");
        };
        assert_eq!(PRODUCTS[state.product], "CNC");
        assert_eq!(state.validity, 1);
        assert!(state.autoslice);
        assert_eq!(
            state.order_type,
            OrderType::Limit,
            "a type picked in the cover order is kept"
        );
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
        let mut app = listed_app();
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
            exchange: "NFO".into(),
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
    async fn the_next_strike_reuses_what_was_sent() {
        type Open = fn(&mut App, usize);
        let openers: [(&str, Open); 3] = [
            ("Watch", buy_from_watch),
            ("Option Chain", buy_from_chain),
            ("palette", |app, strike| buy_from_palette(app, strike, None)),
        ];
        for (name, open) in openers {
            let mut app = strikes_app();
            open(&mut app, 0);
            send_ticket(&mut app, |state| {
                mis_market(state);
                state.qty = "195".to_string();
            });
            open(&mut app, 1);
            assert_eq!(
                fields(&app),
                ("NIFTY26DEC27050CE", "MIS", OrderType::Market, "195"),
                "{name}"
            );
        }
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
    async fn a_cnc_default_product_opens_the_option_chain_with_nrml() {
        let mut app = strikes_app();
        app.default_product = Some(product("CNC"));
        buy_from_chain(&mut app, 0);
        assert_eq!(PRODUCTS[open_ticket_state(&app).product], "NRML");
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
        for key in ['b', 's', 'x'] {
            let mut app = strikes_app();
            buy_from_chain(&mut app, 0);
            send_ticket(&mut app, mis_market);
            app.on_data(DataEvent::Positions(Ok({
                let mut book = crate::tui::data::test_models::positions();
                let mut row = position(STRIKES[0].0, STRIKES[0].1, 650, 0.0, 100.0, 100.0);
                row.exchange = "NFO".into();
                row.product = "NRML".into();
                book.net = vec![row];
                book
            })));
            app.set_pane(PaneId::PortfolioPositions);
            app.on_key(char_key(key));
            let state = open_ticket_state(&app);
            assert_eq!(PRODUCTS[state.product], "NRML", "{key}");
            assert_eq!(state.qty, "650", "{key}");
        }
    }

    #[tokio::test]
    async fn a_holding_sells_as_cnc_after_an_mis_order() {
        let mut app = listed_app();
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

    fn hold(app: &mut App, quantity: i64) {
        app.on_data(DataEvent::Positions(Ok({
            let mut row = crate::tui::data::test_models::positions();
            row.net = vec![position("INFY", 1, quantity, 0.0, 100.0, 100.0)];
            row
        })));
    }

    fn exit_ticket(quantity: i64) -> App {
        let mut app = listed_app();
        hold(&mut app, quantity);
        app.set_pane(PaneId::PortfolioPositions);
        app.set_selection(0);
        app.on_key(char_key('x'));
        edit_ticket(&mut app, |state| state.price = "100".to_string());
        app
    }

    fn enter(app: &mut App) {
        render(app, W, H);
        app.on_key(char_key_code(KeyCode::Enter));
    }

    /// The message on the open ticket, or `None` when a review is on top.
    fn ticket_issue(app: &App) -> Option<String> {
        match app.modals.last() {
            Some(Modal::Ticket(state)) => state.issue.as_ref().map(|issue| issue.message.clone()),
            _ => None,
        }
    }

    #[tokio::test]
    async fn an_exit_is_reviewed_again_when_the_position_has_moved() {
        for (held, now) in [(10, 4), (10, 0), (10, -4), (-10, 0), (-10, -4)] {
            let moved = format!(
                "the position went from {held} to {now}. Check the quantity and review again"
            );

            let mut app = exit_ticket(held);
            enter(&mut app);
            hold(&mut app, now);
            enter(&mut app);
            assert!(
                !app.pending_action,
                "{held} to {now}: the old review was sent"
            );
            assert_eq!(ticket_issue(&app).as_deref(), Some(moved.as_str()));
            assert_eq!(open_ticket_state(&app).qty, "10", "an edit is kept");
            enter(&mut app);
            assert!(matches!(app.modals.last(), Some(Modal::Confirm(_))));
            enter(&mut app);
            assert!(app.pending_action, "the fresh review can be sent");

            let mut app = exit_ticket(held);
            hold(&mut app, now);
            enter(&mut app);
            assert_eq!(ticket_issue(&app).as_deref(), Some(moved.as_str()));
        }

        let mut app = exit_ticket(10);
        enter(&mut app);
        hold(&mut app, 10);
        enter(&mut app);
        assert!(
            app.pending_action,
            "a refresh that changes nothing is ignored"
        );

        let mut app = exit_ticket(10);
        edit_ticket(&mut app, |state| state.side = Side::Buy);
        hold(&mut app, 4);
        enter(&mut app);
        assert!(
            matches!(app.modals.last(), Some(Modal::Confirm(_))),
            "an order that adds to the position does not depend on its size"
        );
    }

    #[tokio::test]
    async fn a_holding_sold_elsewhere_stops_an_open_sell() {
        let mut app = listed_app();
        let held = |quantity| {
            DataEvent::Holdings(Ok(vec![holding("INFY", 1, 100.0, 110.0, 100.0, quantity)]))
        };
        app.on_data(held(7));
        app.set_pane(PaneId::PortfolioHoldings);
        app.on_key(char_key('s'));
        edit_ticket(&mut app, |state| state.price = "100".to_string());
        enter(&mut app);
        app.on_data(held(2));
        enter(&mut app);
        assert!(!app.pending_action);
        assert_eq!(
            ticket_issue(&app).as_deref(),
            Some("the holding went from 7 to 2. Check the quantity and review again")
        );
    }

    #[tokio::test]
    async fn a_sell_of_pledged_shares_stops_when_they_are_gone() {
        let held = |free, pledged| {
            let mut row = holding("INFY", 1, 100.0, 110.0, 100.0, free);
            row.collateral_quantity = pledged;
            DataEvent::Holdings(Ok(vec![row]))
        };
        for key in ['s', 'g'] {
            for (now, reason) in [
                (held(0, 5), None),
                (
                    held(0, 2),
                    Some("pledged part of the holding went from 5 to 2"),
                ),
                (held(5, 0), Some("the holding went from 0 to 5")),
                (
                    DataEvent::Holdings(Ok(Vec::new())),
                    Some("pledged part of the holding went from 5 to 0"),
                ),
            ] {
                let mut app = listed_app();
                app.list_contracts_for_test(&[("NSE", "INFY", 1)]);
                app.on_ws(kiteconnect::ticker::TickerEvent::Connected);
                app.on_data(held(0, 5));
                app.set_pane(PaneId::PortfolioHoldings);
                app.on_key(char_key(key));
                app.on_ws(kiteconnect::ticker::TickerEvent::Ticks(vec![ltp_tick(
                    1, 110.0,
                )]));
                edit_ticket(&mut app, |state| {
                    state.qty = "5".to_string();
                    state.price = "100".to_string();
                    if state.is_gtt() {
                        state.trigger = "101".to_string();
                    }
                });
                enter(&mut app);
                assert!(
                    matches!(app.modals.last(), Some(Modal::Confirm(_))),
                    "{key}"
                );
                app.on_data(now);
                enter(&mut app);
                assert_eq!(app.pending_action, reason.is_none(), "{key} {reason:?}");
                if let Some(reason) = reason {
                    let issue = ticket_issue(&app).unwrap();
                    assert!(issue.contains(reason), "{key}: {issue}");
                }
            }
        }
    }

    #[tokio::test]
    async fn a_modify_cannot_go_to_what_has_already_filled() {
        let order = |filled: f64| {
            let mut order = sample_order("OPEN");
            order.quantity = 10.0;
            order.filled_quantity = filled;
            order.pending_quantity = 10.0 - filled;
            order
        };
        let modify = |filled: f64, quantity: &str| {
            let mut app = listed_app();
            app.list_contracts_for_test(&[("NSE", "INFY", 408_065)]);
            app.on_data(DataEvent::Orders(Ok(vec![order(filled)])));
            app.open_modify_ticket(&order(filled));
            edit_ticket(&mut app, |state| state.qty = quantity.to_string());
            enter(&mut app);
            app
        };
        for quantity in ["7", "8"] {
            let app = modify(8.0, quantity);
            let issue = ticket_issue(&app).expect("the ticket says why");
            assert!(issue.starts_with("8 already filled"), "{issue}");
        }
        let app = modify(8.0, "9");
        let Some(Modal::Confirm(review)) = app.modals.last() else {
            panic!("one share is left to fill");
        };
        assert!(
            review
                .lines
                .contains(&("Qty".to_string(), "9 (8 filled, 1 left)".to_string())),
            "{:?}",
            review.lines
        );

        let mut app = modify(8.0, "9");
        app.on_data(DataEvent::Orders(Ok(vec![order(9.0)])));
        enter(&mut app);
        assert!(!app.pending_action, "the order filled during the review");
        assert!(ticket_issue(&app).unwrap().starts_with("9 already filled"));
    }

    #[tokio::test]
    async fn a_waiting_confirm_is_dropped_when_the_order_fills_further() {
        let order = |filled: f64| {
            let mut order = sample_order("OPEN");
            order.quantity = 10.0;
            order.filled_quantity = filled;
            order.pending_quantity = 10.0 - filled;
            order
        };
        for (filled, waits) in [(7.0, true), (8.0, false)] {
            let mut app = listed_app();
            app.list_contracts_for_test(&[("NSE", "INFY", 408_065)]);
            app.on_data(DataEvent::Orders(Ok(vec![order(7.0)])));
            app.open_modify_ticket(&order(7.0));
            edit_ticket(&mut app, |state| state.qty = "9".to_string());
            enter(&mut app);
            let Some(Modal::Confirm(review)) = app.modals.last() else {
                panic!("the change opens a review");
            };
            review
                .viewport
                .wait_to_confirm(char_key_code(KeyCode::Enter), 1);
            app.on_data(DataEvent::Orders(Ok(vec![order(filled)])));
            let Some(Modal::Confirm(review)) = app.modals.last() else {
                panic!("the review stays open");
            };
            assert_eq!(review.viewport.take_confirm(Some(1)).is_some(), waits);
        }
    }

    #[tokio::test]
    async fn a_queued_enter_cannot_accept_a_change_nobody_has_seen() {
        let mut app = exit_ticket(10);
        enter(&mut app);
        render(&app, W, H);
        hold(&mut app, 4);
        for code in [KeyCode::Enter, KeyCode::Enter, KeyCode::Up, KeyCode::Enter] {
            app.on_key(char_key_code(code));
            assert!(ticket_issue(&app).is_some(), "{code:?} hid the change");
            assert_eq!(open_ticket_state(&app).qty, "10");
        }
        enter(&mut app);
        assert!(matches!(app.modals.last(), Some(Modal::Confirm(_))));

        let mut app = exit_ticket(10);
        hold(&mut app, 4);
        enter(&mut app);
        app.on_key(char_key_code(KeyCode::Esc));
        assert!(app.modals.is_empty(), "Esc always closes the ticket");
    }

    #[tokio::test]
    async fn a_sell_follows_the_part_of_the_holding_its_product_sells() {
        let app_after = |select: &str, free: i64, mtf: i64| {
            let mut app = listed_app();
            let held = |free, mtf| {
                let mut row = holding("INFY", 1, 100.0, 110.0, 100.0, free);
                let mut part = crate::tui::data::test_models::mtf();
                part.quantity = mtf;
                row.mtf = Some(part);
                DataEvent::Holdings(Ok(vec![row]))
            };
            app.on_data(held(7, 5));
            app.set_pane(PaneId::PortfolioHoldings);
            app.on_key(char_key('s'));
            edit_ticket(&mut app, |state| {
                state.price = "100".to_string();
                state.product = product(select);
            });
            app.on_data(held(free, mtf));
            enter(&mut app);
            app
        };
        for (select, free, mtf, moved) in [
            ("CNC", 7, 2, None),
            ("CNC", 3, 5, Some("7 to 3")),
            ("MTF", 3, 5, None),
            ("MTF", 7, 2, Some("5 to 2")),
            ("MIS", 3, 2, None),
        ] {
            let app = app_after(select, free, mtf);
            let issue = ticket_issue(&app);
            assert_eq!(issue.is_some(), moved.is_some(), "{select}: {issue:?}");
            if let (Some(issue), Some(moved)) = (issue, moved) {
                assert!(issue.contains(moved), "{select}: {issue}");
            }
        }
    }

    #[tokio::test]
    async fn a_gtt_for_a_holding_is_checked_again_too() {
        let mut app = listed_app();
        app.on_ws(kiteconnect::ticker::TickerEvent::Connected);
        app.on_ws(kiteconnect::ticker::TickerEvent::Ticks(vec![ltp_tick(
            1, 110.0,
        )]));
        let held = |quantity| {
            DataEvent::Holdings(Ok(vec![holding("INFY", 1, 100.0, 110.0, 100.0, quantity)]))
        };
        app.on_data(held(7));
        app.set_pane(PaneId::PortfolioHoldings);
        app.on_key(char_key('g'));
        enter(&mut app);
        assert!(matches!(app.modals.last(), Some(Modal::Confirm(_))));
        app.on_data(held(2));
        enter(&mut app);
        assert!(!app.pending_action, "the GTT was saved for 7");
        assert!(ticket_issue(&app).unwrap().contains("from 7 to 2"));
    }

    #[tokio::test]
    async fn an_auction_sale_is_checked_against_the_auction_holding() {
        let mut app = listed_app();
        let auction = |quantity| {
            let mut row = crate::tui::data::test_models::auction();
            row.exchange = "NSE".to_string();
            row.tradingsymbol = "INFY".to_string();
            row.instrument_token = 1;
            row.quantity = quantity;
            row.last_price = 100.0;
            row
        };
        app.on_data(DataEvent::Auctions(Ok(vec![auction(7)])));
        app.open_auction_ticket(auction(7));
        enter(&mut app);
        assert!(matches!(app.modals.last(), Some(Modal::Confirm(_))));
        // The same number on another exchange is another auction.
        let mut bse = auction(7);
        bse.exchange = "BSE".to_string();
        app.on_data(DataEvent::Auctions(Ok(vec![bse, auction(2)])));
        enter(&mut app);
        assert!(!app.pending_action);
        assert!(ticket_issue(&app).unwrap().contains("from 7 to 2"));
    }

    /// A review that changes the price of an open order for 10 to 101.
    fn reviewed_modify() -> (App, Order) {
        let mut order = sample_order("OPEN");
        order.quantity = 10.0;
        order.price = 100.0;
        let mut app = listed_app();
        app.list_contracts_for_test(&[("NSE", "INFY", 408_065)]);
        app.on_data(DataEvent::Orders(Ok(vec![order.clone()])));
        app.open_modify_ticket(&order);
        edit_ticket(&mut app, |state| state.price = "101".to_string());
        enter(&mut app);
        assert!(matches!(app.modals.last(), Some(Modal::Confirm(_))));
        (app, order)
    }

    #[tokio::test]
    async fn a_modify_does_not_undo_a_change_made_elsewhere() {
        let (mut app, mut order) = reviewed_modify();
        order.quantity = 4.0;
        app.on_data(DataEvent::Orders(Ok(vec![order.clone()])));
        enter(&mut app);
        assert!(!app.pending_action, "a review for 10 was sent");
        assert_eq!(
            ticket_issue(&app).as_deref(),
            Some("the order is 4 LIMIT @ 100 now. Check your entries and review again")
        );
        enter(&mut app);
        enter(&mut app);
        assert!(app.pending_action, "the fresh review can be sent");

        let (mut app, mut order) = reviewed_modify();
        order.status = "CANCELLED".to_string();
        app.on_data(DataEvent::Orders(Ok(vec![order])));
        for _ in 0..3 {
            enter(&mut app);
            assert!(!app.pending_action);
            assert!(ticket_issue(&app).unwrap().contains("CANCELLED"));
        }
    }

    #[tokio::test]
    async fn an_order_update_shows_its_fill_in_the_open_review() {
        let (mut app, order) = reviewed_modify();
        for (filled, shown) in [
            (3.0, "10 (3 filled, 7 left)"),
            (8.0, "10 (8 filled, 2 left)"),
            (3.0, "10 (8 filled, 2 left)"),
        ] {
            let mut update = order.clone();
            update.status = "UPDATE".to_string();
            update.filled_quantity = filled;
            app.on_ws(kiteconnect::ticker::TickerEvent::OrderUpdate(Box::new(
                update,
            )));
            assert_eq!(review_quantity(&app), shown);
        }
        enter(&mut app);
        assert!(app.pending_action, "a fill alone does not stop a modify");
    }

    fn review_quantity(app: &App) -> &str {
        let Some(Modal::Confirm(review)) = app.modals.last() else {
            panic!("the review stays open");
        };
        let (_, value) = review.lines.iter().find(|(row, _)| row == "Qty").unwrap();
        value
    }

    fn order_update(app: &mut App, order: &Order) {
        app.on_ws(kiteconnect::ticker::TickerEvent::OrderUpdate(Box::new(
            order.clone(),
        )));
    }

    #[tokio::test]
    async fn an_answer_that_comes_late_does_not_undo_a_newer_one() {
        let at = |time: &str| format!("2026-09-24T09:15:{time}").parse().ok();
        // A poll asked for before the fill answers after it.
        let (mut app, order) = reviewed_modify();
        let mut update = order.clone();
        update.filled_quantity = 8.0;
        order_update(&mut app, &update);
        app.on_data(DataEvent::Orders(Ok(vec![order.clone()])));
        assert_eq!(review_quantity(&app), "10 (8 filled, 2 left)");

        // An order update that is older than the last refresh.
        let (mut app, order) = reviewed_modify();
        let mut newer = order.clone();
        newer.quantity = 4.0;
        newer.exchange_update_timestamp = at("03");
        app.on_data(DataEvent::Orders(Ok(vec![newer])));
        let mut late = order;
        late.status = "UPDATE".to_string();
        late.exchange_update_timestamp = at("02");
        order_update(&mut app, &late);
        enter(&mut app);
        assert!(!app.pending_action);
        assert!(ticket_issue(&app).unwrap().starts_with("the order is 4 "));

        // Two overlapping reads of the positions.
        let mut app = exit_ticket(10);
        enter(&mut app);
        let asked_at = std::time::Instant::now();
        let later = asked_at + std::time::Duration::from_millis(1);
        for (asked_at, quantity) in [(later, 0), (asked_at, 10)] {
            let mut book = app.positions.clone().unwrap();
            book.net[0].quantity = quantity;
            app.on_data(DataEvent::Refreshed {
                asked_at,
                book: Box::new(DataEvent::Positions(Ok(book))),
            });
        }
        enter(&mut app);
        assert!(!app.pending_action, "the older answer brought 10 back");
        assert!(ticket_issue(&app).unwrap().contains("from 10 to 0"));
    }

    #[tokio::test]
    async fn an_order_changed_just_now_opens_only_after_a_refresh() {
        let (mut app, mut order) = reviewed_modify();
        enter(&mut app);
        assert!(app.pending_action && app.modals.is_empty());
        app.open_modify_ticket(&order);
        assert!(app.modals.is_empty(), "the change is on its way");
        app.on_data(DataEvent::OrderModified(Ok(order.order_id.clone())));
        app.open_modify_ticket(&order);
        assert!(app.modals.is_empty(), "the row is from before the change");
        order.price = 101.0;
        app.on_data(DataEvent::Refreshed {
            asked_at: std::time::Instant::now(),
            book: Box::new(DataEvent::Orders(Ok(vec![order.clone()]))),
        });
        app.open_modify_ticket(&order);
        assert!(matches!(app.modals.last(), Some(Modal::Ticket(_))));
    }

    #[tokio::test]
    async fn an_order_that_left_the_book_is_not_modified() {
        let (mut app, _) = reviewed_modify();
        app.on_data(DataEvent::Orders(Ok(Vec::new())));
        enter(&mut app);
        assert!(!app.pending_action);
        assert!(
            ticket_issue(&app)
                .unwrap()
                .contains("not in the order book")
        );
    }

    #[tokio::test]
    async fn a_modify_with_a_fixed_quantity_shows_the_change_and_the_fill() {
        for (variety, price) in [("iceberg", "101"), ("co", "101")] {
            let mut order = sample_order("OPEN");
            order.variety = variety.to_string();
            order.quantity = 10.0;
            order.price = 100.0;
            let mut app = listed_app();
            app.list_contracts_for_test(&[("NSE", "INFY", 408_065)]);
            app.on_data(DataEvent::Orders(Ok(vec![order.clone()])));
            app.open_modify_ticket(&order);
            edit_ticket(&mut app, |state| state.price = price.to_string());
            enter(&mut app);
            assert_eq!(review_quantity(&app), "10 (unchanged)", "{variety}");
            order.filled_quantity = 3.0;
            order_update(&mut app, &order);
            assert_eq!(review_quantity(&app), "10 (unchanged, 3 filled)");

            order.quantity = 7.0;
            order.price = 102.0;
            app.on_data(DataEvent::Orders(Ok(vec![order])));
            enter(&mut app);
            for (width, height) in [(80, 10), (W, H)] {
                let text = screen(&app, width, height);
                assert!(
                    text.contains("the order is 7 LIMIT @ 102 now."),
                    "{variety} at {width}x{height}:\n{text}"
                );
            }
            enter(&mut app);
            assert_eq!(review_quantity(&app), "7 (unchanged, 3 filled)");
        }
    }

    #[tokio::test]
    async fn ticket_prefs_fno_does_not_leak_to_equity() {
        let mut app = strikes_app();
        buy_from_chain(&mut app, 0);
        send_ticket(&mut app, mis_market);
        app.list_contracts_for_test(&[("NSE", "INFY", 5)]);
        app.open_ticket(Side::Buy, "NSE".into(), "INFY".into(), 5, 0, None);
        assert_eq!(fields(&app), ("INFY", "CNC", OrderType::Limit, "1"));
    }

    #[tokio::test]
    async fn ticket_prefs_explicit_product_wins_over_remembered() {
        let mut app = listed_app();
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
        let mut app = listed_app();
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
        let mut app = listed_app();
        app.open_ticket(Side::Buy, "NSE".to_string(), "INFY".to_string(), 1, 0, None);
        edit_ticket(&mut app, |state| {
            state.order_type = OrderType::Market;
            state.modify = Some(ModifyTarget {
                parent_order_id: None,
                order_id: "OID1".to_string(),
                variety: "regular".to_string(),
                quantity_editable: true,
                seen: SeenOrder::default(),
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
        let mut app = listed_app();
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
}
