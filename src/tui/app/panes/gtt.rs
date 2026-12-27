use super::super::modals::cancellation::batch_review_lines;
use super::super::{App, Modal, PRODUCTS, Side, ToastLevel};
use crate::cli::StreamMode;
use crate::tui::data::{self, Gtt};
use crate::tui::subscriptions::{Demands, Reserve};
use crate::tui::ticket::{ConfirmState, GttTarget, PendingAction, gtt_terms, tick_price};
use crossterm::event::{KeyCode, KeyEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GttSort {
    #[default]
    Created,
    Status,
    Symbol,
    Type,
}

impl GttSort {
    pub const ALL: [Self; 4] = [Self::Created, Self::Status, Self::Symbol, Self::Type];

    pub(in crate::tui::app) fn next(self) -> Self {
        match self {
            GttSort::Created => GttSort::Status,
            GttSort::Status => GttSort::Symbol,
            GttSort::Symbol => GttSort::Type,
            GttSort::Type => GttSort::Created,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            GttSort::Created => "created ▼",
            GttSort::Status => "status ▲",
            GttSort::Symbol => "symbol ▲",
            GttSort::Type => "type ▲",
        }
    }
}

pub(in crate::tui::app) fn gtt_key(gtt: &Gtt) -> i64 {
    gtt.id
}

pub fn gtts_order(gtts: &[Gtt], mode: GttSort) -> Vec<usize> {
    let mut order: Vec<usize> = (0..gtts.len()).collect();
    match mode {
        GttSort::Created => order.sort_by(|&a, &b| {
            gtts[b]
                .created_at
                .cmp(&gtts[a].created_at)
                .then_with(|| gtts[b].id.cmp(&gtts[a].id))
        }),
        GttSort::Status => {
            order.sort_by(|&a, &b| gtts[a].status.cmp(&gtts[b].status));
        }
        GttSort::Symbol => order.sort_by(|&a, &b| {
            gtts[a]
                .condition
                .tradingsymbol
                .cmp(&gtts[b].condition.tradingsymbol)
        }),
        GttSort::Type => {
            order.sort_by(|&a, &b| gtts[a].trigger_type.cmp(&gtts[b].trigger_type));
        }
    }
    order
}

/// Why the ticket cannot edit a GTT, if it would lose part of it.
pub(in crate::tui::app) fn gtt_edit_refusal(gtt: &Gtt) -> Option<String> {
    let Some(order) = gtt.orders.first() else {
        return Some("GTT has no order leg".to_string());
    };

    // The ticket holds one product for every leg, so it cannot edit a GTT
    // whose legs differ or use a product it does not know.
    let product = order.product.as_str();
    if !PRODUCTS.contains(&product) || gtt.orders.iter().any(|leg| leg.product != product) {
        return Some(format!(
            "GTT {} has products the TUI cannot edit; modify it on Kite Web",
            gtt.id
        ));
    }

    // It writes these types only, and reads any other as one of them.
    let (legs, trailing) = match gtt.trigger_type.as_str() {
        "single" => (1, false),
        "two-leg" => (2, false),
        "trailing-single" => (1, true),
        "trailing-two-leg" => (2, true),
        other => {
            return Some(format!(
                "GTT {} has the type {other}, which the TUI cannot edit; modify it on Kite Web",
                gtt.id
            ));
        }
    };
    if gtt.orders.len() != legs || gtt.condition.trigger_values.len() != legs {
        return Some(format!(
            "GTT {} has triggers or orders the TUI cannot edit; modify it on Kite Web",
            gtt.id
        ));
    }

    // It writes one trailing distance, and orders for the instrument it watches.
    let points = &gtt.condition.trailing_points;
    if points.len() > 1 || (!trailing && points.iter().any(|points| *points != 0.0)) {
        return Some(format!(
            "GTT {} has trailing distances the TUI cannot edit; modify it on Kite Web",
            gtt.id
        ));
    }
    let watched = (&gtt.condition.exchange, &gtt.condition.tradingsymbol);
    if let Some(leg) = gtt
        .orders
        .iter()
        .find(|leg| (&leg.exchange, &leg.tradingsymbol) != watched)
    {
        return Some(format!(
            "GTT {} places an order for {}:{}, not for the instrument it watches; modify it on Kite Web",
            gtt.id, leg.exchange, leg.tradingsymbol
        ));
    }
    if gtt
        .orders
        .iter()
        .any(|leg| leg.quantity < 1.0 || leg.quantity.fract() != 0.0)
    {
        return Some(format!(
            "GTT {} has a quantity the TUI cannot edit; modify it on Kite Web",
            gtt.id
        ));
    }

    // It holds one side too, and trails SELL triggers only.
    let side = order.transaction_type.as_str();
    if !matches!(side, "BUY" | "SELL") || gtt.orders.iter().any(|leg| leg.transaction_type != side)
    {
        return Some(format!(
            "GTT {} has order sides the TUI cannot edit; modify it on Kite Web",
            gtt.id
        ));
    }
    if trailing && side != "SELL" {
        return Some(format!(
            "GTT {} is a trailing {side} trigger, which the TUI cannot edit; modify it on Kite Web",
            gtt.id
        ));
    }

    // The ticket writes LIMIT legs only, so another type would be lost.
    let leg = gtt.orders.iter().find(|leg| leg.order_type != "LIMIT")?;
    Some(format!(
        "GTT {} places a {} order, which the TUI cannot edit; modify it on Kite Web",
        gtt.id, leg.order_type
    ))
}

impl App {
    fn resolve_token(&self, exchange: &str, tradingsymbol: &str) -> u32 {
        let Some(store) = &self.instruments else {
            return 0;
        };
        store
            .by_exact_symbol(tradingsymbol)
            .into_iter()
            .find(|inst| inst.exchange == exchange && inst.tradingsymbol == tradingsymbol)
            .map_or(0, |inst| inst.instrument_token)
    }

    /// Finds the instrument of each active GTT, so that the pane can show its live price.
    /// An exchange can give the token of an expired contract to another one, so this looks
    /// up the symbol, as the modify ticket does, and leaves out a GTT that has ended.
    pub(in crate::tui::app) fn link_gtts(&mut self) {
        self.gtt_tokens = self
            .gtts
            .iter()
            .flatten()
            .filter(|gtt| gtt.status == "active")
            .map(|gtt| {
                let condition = &gtt.condition;
                let token = self.resolve_token(&condition.exchange, &condition.tradingsymbol);
                (gtt.id, token)
            })
            .filter(|(_, token)| *token != 0)
            .collect();
        self.sync_subscriptions();
    }

    pub(in crate::tui::app) fn gtt_demands(&self) -> Demands {
        let mut demands = Demands::default();
        for token in self.gtt_tokens.values() {
            demands.want(Reserve::Visible, *token, StreamMode::Ltp);
        }
        demands
    }

    pub fn gtt_ltp(&self, gtt: &Gtt) -> Option<f64> {
        self.live_ltp(*self.gtt_tokens.get(&gtt.id)?)
    }

    pub(in crate::tui::app) fn on_gtt_result(
        &mut self,
        verb: &str,
        result: Result<String, String>,
    ) {
        self.pending_action = false;
        match result {
            Ok(trigger_id) => {
                self.toast(ToastLevel::Success, format!("GTT {verb}: {trigger_id}"));
                data::spawn_refresh_gtts(self.client.clone(), self.events_tx.clone());
            }
            Err(err) => {
                self.toast(
                    ToastLevel::Error,
                    format!("GTT {verb} request failed: {err}"),
                );
                data::spawn_refresh_gtts(self.client.clone(), self.events_tx.clone());
            }
        }
    }

    pub(in crate::tui::app) fn key_gtt(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char(' ') => {
                if let Some(gtt) = self.selected_gtt() {
                    self.books.gtt_marks.toggle(gtt.id);
                }
                return;
            }
            KeyCode::Char('x') if !self.books.gtt_marks.is_empty() => {
                if !self.trading_disabled() {
                    self.open_gtts_delete_confirm();
                }
                return;
            }
            KeyCode::Char('x' | 'm') => {}
            _ => return,
        }
        let Some(gtt) = self.selected_gtt() else {
            return;
        };
        match key.code {
            KeyCode::Char('x') => {
                if self.trading_disabled() {
                    return;
                }
                let triggers = gtt
                    .condition
                    .trigger_values
                    .iter()
                    .map(std::string::ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                let order_line = if gtt.orders.is_empty() {
                    ".".to_string()
                } else {
                    gtt.orders
                        .iter()
                        .map(|order| {
                            format!(
                                "{} {} @ {}",
                                order.transaction_type, order.quantity, order.price
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(" / ")
                };
                self.modals
                    .push(Modal::Confirm(Box::new(ConfirmState::plain(
                        "Delete GTT".to_string(),
                        vec![
                            ("Trigger".to_string(), gtt.id.to_string()),
                            (
                                "Symbol".to_string(),
                                format!(
                                    "{}:{}",
                                    gtt.condition.exchange, gtt.condition.tradingsymbol
                                ),
                            ),
                            ("Trigger at".to_string(), triggers),
                            ("Order".to_string(), order_line),
                            ("Status".to_string(), gtt.status.clone()),
                        ],
                        PendingAction::DeleteGtt { trigger_id: gtt.id },
                    ))));
            }
            KeyCode::Char('m') => {
                if gtt.status != "active" {
                    self.toast(ToastLevel::Error, format!("GTT {} is not active", gtt.id));
                    return;
                }
                self.open_gtt_modify(&gtt);
            }
            _ => {}
        }
    }

    pub(in crate::tui::app) fn open_gtt_modify(&mut self, gtt: &Gtt) {
        if self.gtt_writes.contains(&gtt.id) {
            self.toast_still_changing("GTT");
            return;
        }
        if let Some(refusal) = gtt_edit_refusal(gtt) {
            self.toast(ToastLevel::Error, refusal);
            return;
        }
        let order = &gtt.orders[0];
        let side = if order.transaction_type == "SELL" {
            Side::Sell
        } else {
            Side::Buy
        };
        let token = self.resolve_token(&gtt.condition.exchange, &gtt.condition.tradingsymbol);

        let is_oco = gtt.orders.len() >= 2 && gtt.condition.trigger_values.len() >= 2;
        let stoploss = if is_oco { side.oco_stoploss_index() } else { 0 };
        let first = &gtt.orders[stoploss];
        #[expect(
            clippy::cast_possible_truncation,
            reason = "GTT wire quantity uses f64 and keeps the existing integer conversion"
        )]
        let quantity = first.quantity as i64;
        self.open_gtt_ticket(
            side,
            gtt.condition.exchange.clone(),
            gtt.condition.tradingsymbol.clone(),
            token,
            quantity,
            Some(&order.product),
            Some(first.price),
            gtt.condition.trigger_values.get(stoploss).copied(),
            Some(GttTarget {
                id: gtt.id,
                seen: gtt_terms(gtt),
            }),
        );
        if is_oco && let Some(Modal::Ticket(state)) = self.modals.last_mut() {
            let target = 1 - stoploss;
            let leg = &gtt.orders[target];
            state.gtt_oco = true;
            state.qty2 = format!("{}", leg.quantity);
            state.price2 = tick_price(leg.price, state.tick_size);
            state.trigger2 = tick_price(gtt.condition.trigger_values[target], state.tick_size);
        }
        if gtt.trigger_type.starts_with("trailing-")
            && let Some(Modal::Ticket(state)) = self.modals.last_mut()
        {
            state.gtt_trailing = true;
            // Without a saved distance the field stays empty, so the review asks for one.
            state.trailing_points = gtt
                .condition
                .trailing_points
                .first()
                .map(|points| tick_price(*points, state.tick_size))
                .unwrap_or_default();
        }
    }

    pub fn gtts_display_order(&self) -> Vec<usize> {
        let Some(gtts) = self.gtts.as_deref() else {
            return Vec::new();
        };
        self.books
            .gtt
            .cached_order(self.gtts_gen, |sort| gtts_order(gtts, sort))
    }

    pub fn gtts_display_row(&self, display: &[usize]) -> usize {
        let gtts = self.gtts.as_deref().unwrap_or_default();
        self.books
            .gtt
            .display_row(display, |i| gtts.get(i).map(gtt_key))
    }

    pub(in crate::tui::app) fn toggle_all_gtt_marks(&mut self) {
        let ids = self
            .gtts
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(gtt_key)
            .collect();
        self.books.gtt_marks.toggle_all(ids);
    }

    pub fn is_gtt_marked(&self, trigger_id: i64) -> bool {
        self.books.gtt_marks.contains(&trigger_id)
    }

    /// The marked GTTs in the order the pane lists them.
    pub(in crate::tui::app) fn marked_gtts(&self) -> Vec<Gtt> {
        let gtts = self.gtts.as_deref().unwrap_or_default();
        self.gtts_display_order()
            .into_iter()
            .filter_map(|index| gtts.get(index))
            .filter(|gtt| self.is_gtt_marked(gtt.id))
            .cloned()
            .collect()
    }

    fn open_gtts_delete_confirm(&mut self) {
        let gtts = self.marked_gtts();
        if gtts.is_empty() {
            return;
        }
        let lines = batch_review_lines(
            "GTTs",
            "GTT",
            gtts.iter().map(|gtt| {
                format!(
                    "{} · {}:{} · {}",
                    gtt.id, gtt.condition.exchange, gtt.condition.tradingsymbol, gtt.status
                )
            }),
        );
        let noun = if gtts.len() == 1 { "GTT" } else { "GTTs" };
        self.modals
            .push(Modal::Confirm(Box::new(ConfirmState::plain(
                format!("Delete {} {noun}", gtts.len()),
                lines,
                PendingAction::DeleteGtts {
                    trigger_ids: gtts.iter().map(|gtt| gtt.id).collect(),
                },
            ))));
    }

    fn selected_gtt(&self) -> Option<Gtt> {
        let order = self.gtts_display_order();
        let gtts = self.gtts.as_deref().unwrap_or_default();
        self.books
            .gtt
            .target(&order, |i| gtts.get(i).map(gtt_key))
            .and_then(|natural| gtts.get(natural))
            .cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::test_support::{
        H, W, char_key, click, ltp_tick, master_inst, mock_app, open_ticket_state, region_of,
        render, screen, test_app,
    };
    use super::super::super::{App, GttSort, Modal, Side, ui};
    use super::gtts_order;
    use crate::tui::data::{DataEvent, Gtt};
    use crate::tui::event::AppEvent;
    use crate::tui::instruments::InstrumentStore;
    use crate::tui::ticket::{PendingAction, TicketField, build_confirm, gtt_wire_form};
    use crate::tui::workspace::{PaneId, Preset};
    use crossterm::event::{KeyCode, KeyEvent};
    use kiteconnect::ticker::TickerEvent;
    use std::sync::Arc;
    use std::time::Duration;

    fn gtt(id: i64, created: &str, status: &str, symbol: &str, trigger_type: &str) -> Gtt {
        {
            let mut row = crate::tui::data::test_models::gtt();
            row.id = id;
            row.trigger_type = trigger_type.into();
            row.status = status.into();
            row.created_at = created.replace(' ', "T").parse().ok();
            row.condition = {
                let mut row = crate::tui::data::test_models::gtt_condition();
                row.exchange = "NSE".into();
                row.tradingsymbol = symbol.into();
                row.trigger_values = vec![100.0];
                row.last_price = 95.0;
                row.trailing_points = Vec::new();
                row
            };
            row.orders = vec![];
            row
        }
    }

    #[test]
    fn gtt_sort_supports_created_status_symbol_and_type() {
        let gtts = [
            gtt(1, "2026-07-20 10:00:00", "triggered", "ZZZ", "single"),
            gtt(2, "2026-07-22 10:00:00", "active", "AAA", "two-leg"),
            gtt(3, "2026-07-21 10:00:00", "disabled", "MMM", "trailing"),
        ];
        assert_eq!(gtts_order(&gtts, GttSort::Created), vec![1, 2, 0]);
        assert_eq!(gtts_order(&gtts, GttSort::Status), vec![1, 2, 0]);
        assert_eq!(gtts_order(&gtts, GttSort::Symbol), vec![1, 2, 0]);
        assert_eq!(gtts_order(&gtts, GttSort::Type), vec![0, 2, 1]);
    }

    #[test]
    fn the_ltp_column_shows_the_live_price_and_not_the_one_saved_with_the_trigger() {
        const INFY: u32 = 408_065;
        let gtts = || {
            let mut row = gtt(42, "2026-12-01 10:00:00", "active", "INFY", "single");
            row.condition.trigger_values = vec![1400.0];
            row.condition.last_price = 1500.0;
            AppEvent::Data(DataEvent::Gtts(Ok(vec![row])))
        };
        let instruments = || {
            let store = InstrumentStore::new(vec![
                master_inst("BSE", "BSE", "INFY", 128_083_204),
                master_inst("NSE", "NSE", "INFY", INFY),
            ]);
            AppEvent::Data(DataEvent::Instruments(Ok(Arc::new(store))))
        };
        let subscribed = |app: &App| app.desired_subscriptions().into_keys().collect::<Vec<_>>();
        for events in [[gtts(), instruments()], [instruments(), gtts()]] {
            let mut app = test_app();
            app.set_workspace(Preset::Orders);
            for event in events {
                app.on_event(event);
            }
            assert_eq!(subscribed(&app), vec![INFY]);
            let row = |app: &App| {
                let text = screen(app, W, H);
                let row = text.lines().find(|line| line.contains("1,400.00"));
                row.expect("the GTT row").to_string()
            };
            assert!(!row(&app).contains("1,500.00"), "{}", row(&app));

            app.on_ws(TickerEvent::Ticks(vec![ltp_tick(INFY, 1405.0)]));
            assert!(row(&app).contains("1,405.00"), "{}", row(&app));

            app.set_workspace(Preset::Invest);
            assert!(subscribed(&app).is_empty(), "the pane is off screen");

            app.set_workspace(Preset::Orders);
            app.on_ws(TickerEvent::Ticks(vec![ltp_tick(INFY, 1405.0)]));
            let mut ended = app.gtts.clone().unwrap();
            ended[0].status = "triggered".into();
            app.on_event(AppEvent::Data(DataEvent::Gtts(Ok(ended))));
            assert!(subscribed(&app).is_empty(), "the GTT has ended");
            assert!(!row(&app).contains("1,405.00"), "{}", row(&app));
        }
    }

    /// An active GTT to sell INFY with one leg for each of `products`.
    fn sell_gtt(exchange: &str, products: &[&str]) -> Gtt {
        let mut row = gtt(42, "", "active", "INFY", "single");
        row.condition.exchange = exchange.into();
        row.condition.last_price = 1100.0;
        row.condition.trigger_values = vec![1000.0, 1150.0];
        row.condition.trigger_values.truncate(products.len());
        if products.len() == 2 {
            row.trigger_type = "two-leg".into();
        }
        row.orders = products
            .iter()
            .zip([990.0, 1150.0])
            .map(|(product, price)| {
                let mut leg = crate::tui::data::test_models::gtt_order();
                leg.exchange = exchange.into();
                leg.tradingsymbol = "INFY".into();
                leg.transaction_type = "SELL".into();
                leg.quantity = 50.0;
                leg.price = price;
                leg.product = (*product).into();
                leg
            })
            .collect();
        row
    }

    #[test]
    fn editing_a_gtt_trigger_keeps_its_product() {
        for (exchange, segment, product) in [
            ("NSE", "NSE", "MTF"),
            ("NSE", "NSE", "CNC"),
            ("NFO", "NFO-OPT", "NRML"),
            ("NFO", "NFO-OPT", "MIS"),
        ] {
            for legs in [1, 2] {
                let mut app = test_app();
                app.instruments = Some(Arc::new(InstrumentStore::new(vec![master_inst(
                    exchange, segment, "INFY", 1001,
                )])));
                app.open_gtt_modify(&sell_gtt(exchange, &vec![product; legs]));
                let Some(Modal::Ticket(state)) = app.modals.last_mut() else {
                    panic!("{exchange} {product}: the ticket opens");
                };
                state.trigger = "1010".into();
                assert!(!state.visible_fields().contains(&TicketField::Product));
                let confirm = build_confirm(state, Some(1100.0), 0).unwrap();
                assert!(matches!(
                    confirm.action,
                    PendingAction::ModifyGtt { trigger_id: 42, .. }
                ));
                let (_, _, orders) = gtt_wire_form(&confirm.action);
                assert_eq!(orders.as_array().map(Vec::len), Some(legs));
                for order in orders.as_array().unwrap() {
                    assert_eq!(order["product"], product, "{exchange}, {legs} legs");
                }
            }
        }
    }

    #[test]
    fn a_gtt_with_products_the_ticket_cannot_hold_is_not_opened() {
        for products in [&["CNC", "MTF"][..], &["CO"], &[""]] {
            let mut app = test_app();
            app.instruments = Some(Arc::new(InstrumentStore::new(vec![master_inst(
                "NSE", "NSE", "INFY", 1001,
            )])));
            app.open_gtt_modify(&sell_gtt("NSE", products));
            assert!(app.modals.is_empty(), "{products:?}");
            assert!(
                app.toasts()
                    .iter()
                    .any(|toast| toast.text.contains("modify it on Kite Web")),
                "{products:?}"
            );
        }
    }

    #[test]
    fn a_gtt_that_places_a_market_order_is_not_turned_into_a_limit_one() {
        for legs in [1, 2] {
            let mut app = test_app();
            app.instruments = Some(Arc::new(InstrumentStore::new(vec![master_inst(
                "NSE", "NSE", "INFY", 1001,
            )])));
            let mut gtt = sell_gtt("NSE", &vec!["CNC"; legs]);
            let last = gtt.orders.last_mut().unwrap();
            last.order_type = "MARKET".into();
            last.price = 0.0;
            app.open_gtt_modify(&gtt);
            assert!(app.modals.is_empty(), "{legs} legs");
            let text = &app.toasts().back().unwrap().text;
            assert!(
                text.contains("MARKET") && text.contains("Kite Web"),
                "{text}"
            );
        }
    }

    #[test]
    fn a_gtt_the_ticket_cannot_keep_whole_is_not_opened() {
        for legs in [1, 2] {
            let mut trailing = sell_gtt("NFO", &vec!["NRML"; legs]);
            trailing.trigger_type = ["trailing-single", "trailing-two-leg"][legs - 1].into();
            trailing.condition.trailing_points = vec![2.0];
            for order in &mut trailing.orders {
                order.transaction_type = "BUY".into();
            }
            let mut unknown = trailing.clone();
            unknown.trigger_type = "trailing".into();
            let mut side = sell_gtt("NFO", &vec!["NRML"; legs]);
            side.orders.last_mut().unwrap().transaction_type = "sell".into();
            let mut plain = sell_gtt("NFO", &vec!["NRML"; legs]);
            plain.condition.trailing_points.clear();
            let mut distance = plain.clone();
            distance.condition.trailing_points = vec![2.0];
            let mut distances = distance.clone();
            distances.trigger_type = trailing.trigger_type.clone();
            distances.condition.trailing_points.push(5.0);
            let mut other = plain.clone();
            other.orders.last_mut().unwrap().tradingsymbol = "TCS".into();
            let mut part = plain.clone();
            part.orders.last_mut().unwrap().quantity = 1.5;
            let mut none = plain;
            none.orders.last_mut().unwrap().quantity = 0.0;
            let mut cases = vec![
                (distance, "trailing distances"),
                (distances, "trailing distances"),
                (other, "an order for NFO:TCS"),
                (part, "a quantity"),
                (none, "a quantity"),
                (trailing, "trailing BUY"),
                (unknown, "the type trailing,"),
                (side, "order sides"),
            ];
            if legs == 2 {
                let mut mixed = sell_gtt("NFO", &["NRML"; 2]);
                mixed.orders[1].transaction_type = "BUY".into();
                let mut short = sell_gtt("NFO", &["NRML"; 2]);
                short.orders.pop();
                cases.extend([(mixed, "order sides"), (short, "triggers or orders")]);
            }
            for (gtt, reason) in cases {
                let mut app = test_app();
                app.instruments = Some(Arc::new(InstrumentStore::new(vec![master_inst(
                    "NFO", "NFO-FUT", "INFY", 1001,
                )])));
                app.open_gtt_modify(&gtt);
                assert!(app.modals.is_empty(), "{reason}, {legs} legs");
                let text = &app.toasts().back().unwrap().text;
                assert!(text.contains(reason) && text.contains("Kite Web"), "{text}");
            }
        }
    }

    #[test]
    fn a_trailing_distance_below_a_paisa_is_kept() {
        let mut app = test_app();
        let mut contract = master_inst("CDS", "CDS-FUT", "INFY", 1001);
        contract.tick_size = 0.0025;
        app.instruments = Some(Arc::new(InstrumentStore::new(vec![contract])));
        let mut gtt = sell_gtt("CDS", &["NRML"]);
        gtt.trigger_type = "trailing-single".into();
        gtt.condition.trailing_points = vec![0.0125];
        app.open_gtt_modify(&gtt);
        let Some(Modal::Ticket(state)) = app.modals.last() else {
            panic!("expected modify ticket");
        };
        assert_eq!(state.trailing_points, "0.0125");
    }

    #[test]
    fn a_trailing_distance_kite_left_out_is_asked_for() {
        let mut app = test_app();
        app.instruments = Some(Arc::new(InstrumentStore::new(vec![master_inst(
            "NSE", "NSE", "INFY", 1001,
        )])));
        let mut gtt = sell_gtt("NSE", &["CNC"]);
        gtt.trigger_type = "trailing-single".into();
        gtt.condition.trailing_points.clear();
        app.open_gtt_modify(&gtt);
        let Some(Modal::Ticket(state)) = app.modals.last() else {
            panic!("expected modify ticket");
        };
        let issue = build_confirm(state, Some(1100.0), 0).unwrap_err();
        assert_eq!(issue.field, Some(TicketField::TrailPoints));
    }

    #[test]
    fn gtt_modify_preserves_trailing_type_and_points() {
        let mut app = test_app();
        app.instruments = Some(Arc::new(InstrumentStore::new(vec![master_inst(
            "NSE", "NSE", "INFY", 408_065,
        )])));
        let gtt = {
            let mut row = crate::tui::data::test_models::gtt();
            row.id = 77;
            row.trigger_type = "trailing-single".into();
            row.status = "active".into();
            row.created_at = (String::new()).replace(' ', "T").parse().ok();
            row.condition = {
                let mut row = crate::tui::data::test_models::gtt_condition();
                row.exchange = "NSE".into();
                row.tradingsymbol = "INFY".into();
                row.trigger_values = vec![1500.0];
                row.last_price = 1520.0;
                row.trailing_points = vec![2.0];
                row
            };
            row.orders = vec![{
                let mut row = crate::tui::data::test_models::gtt_order();
                row.transaction_type = "SELL".into();
                row.quantity = 10.0;
                row.price = 1499.0;
                row.product = "CNC".into();
                row
            }];
            row
        };
        app.open_gtt_modify(&gtt);
        let Some(Modal::Ticket(state)) = app.modals.last() else {
            panic!("expected modify ticket");
        };
        assert!(state.gtt_trailing);
        assert_eq!(state.trailing_points, "2.00");
        let confirm = crate::tui::ticket::build_confirm(state, Some(1520.0), 0).unwrap();
        assert!(matches!(confirm.action, PendingAction::ModifyGtt { .. }));
        assert_eq!(gtt_wire_form(&confirm.action).0, "trailing-single");
    }

    #[tokio::test]
    async fn a_gtt_waits_for_a_live_price_so_its_direction_cannot_flip() {
        let mut app = test_app();
        app.instruments = Some(Arc::new(InstrumentStore::new(vec![master_inst(
            "NSE", "NSE", "INFY", 408_065,
        )])));
        // A stop loss under the market, with its limit under the trigger.
        let mut stop_loss = gtt(42, "2026-12-01 10:00:00", "active", "INFY", "single");
        stop_loss.condition.exchange = "NSE".into();
        stop_loss.condition.trigger_values = vec![1450.0];
        stop_loss.orders = oco_with_uneven_legs().orders;
        stop_loss.orders.truncate(1);
        stop_loss.orders[0].price = 1445.0;

        assert!(!app.desired_subscriptions().contains_key(&408_065));
        app.open_gtt_modify(&stop_loss);
        assert!(app.desired_subscriptions().contains_key(&408_065));

        let enter = KeyEvent::from(KeyCode::Enter);
        app.on_key(enter);
        let Some(Modal::Ticket(state)) = app.modals.last() else {
            panic!("expected the ticket to stay open");
        };
        assert!(
            state
                .issue
                .as_ref()
                .is_some_and(|issue| issue.message.contains("no live price"))
        );

        app.on_ws(TickerEvent::Connected);
        app.on_ws(TickerEvent::Ticks(vec![ltp_tick(408_065, 1500.0)]));
        app.on_key(enter);
        let Some(Modal::Confirm(confirm)) = app.modals.last() else {
            panic!("expected the review");
        };
        assert!(matches!(confirm.action, PendingAction::ModifyGtt { .. }));
        let (_, condition, _) = gtt_wire_form(&confirm.action);
        assert_eq!(condition["last_price"], 1500.0);
    }

    fn review_stop(app: &mut App, modify: Option<i64>) {
        app.instruments = Some(Arc::new(InstrumentStore::new(vec![master_inst(
            "NSE", "NSE", "INFY", 408_065,
        )])));
        app.on_ws(TickerEvent::Connected);
        app.open_gtt_ticket(
            Side::Sell,
            "NSE".into(),
            "INFY".into(),
            408_065,
            10,
            Some("CNC"),
            Some(1445.0),
            Some(1450.0),
            modify.map(i64::into),
        );
        app.on_ws(TickerEvent::Ticks(vec![ltp_tick(408_065, 1500.0)]));
        app.press(KeyCode::Enter);
        render(app, W, H);
    }

    #[tokio::test]
    async fn gtt_sends_the_price_at_confirmation_for_both_create_and_modify() {
        use httpmock::Method::{POST, PUT};
        for (id, method, path) in [
            (None, POST, "/gtt/triggers"),
            (Some(42), PUT, "/gtt/triggers/42"),
        ] {
            let server = httpmock::MockServer::start_async().await;
            let condition = serde_json::json!({
                "exchange": "NSE", "tradingsymbol": "INFY",
                "last_price": 1490.0, "trigger_values": [1450.0],
            });
            let orders = serde_json::json!([{
                "exchange": "NSE", "tradingsymbol": "INFY", "transaction_type": "SELL",
                "order_type": "LIMIT", "price": 1445.0, "product": "CNC", "quantity": 10,
            }]);
            let write = server
                .mock_async(|when, then| {
                    when.method(method)
                        .path(path)
                        .form_urlencoded_tuple("type", "single")
                        .form_urlencoded_tuple("condition", condition.to_string())
                        .form_urlencoded_tuple("orders", orders.to_string());
                    then.json_body(
                        serde_json::json!({"status":"success","data":{"trigger_id":42}}),
                    );
                })
                .await;
            let (mut app, mut events) = mock_app(&server);
            review_stop(&mut app, id);
            app.on_ws(TickerEvent::Ticks(vec![
                ltp_tick(408_065, 1490.0),
                ltp_tick(123, 999.0),
            ]));
            if id.is_some() {
                let yes = region_of(&app, |action| action == ui::HitAction::Key(char_key('y')));
                click(&mut app, W, H, yes.rect.x, yes.rect.y);
            } else {
                app.press(KeyCode::Enter);
            }
            assert!(app.pending_action);
            let reply = tokio::time::timeout(Duration::from_secs(5), events.recv())
                .await
                .expect("GTT reply");
            write.assert_calls_async(1).await;
            match (id, reply) {
                (None, Some(AppEvent::Data(DataEvent::GttPlaced(Ok(id)))))
                | (Some(_), Some(AppEvent::Data(DataEvent::GttModified(Ok(id))))) => {
                    assert_eq!(id, "42");
                }
                other => panic!("unexpected reply: {other:?}"),
            }
        }
    }

    fn stop_for(trigger: f64, price: f64) -> Gtt {
        let mut stop = gtt(42, "2026-12-01 10:00:00", "active", "INFY", "single");
        stop.condition.exchange = "NSE".into();
        stop.condition.trigger_values = vec![trigger];
        stop.orders = oco_with_uneven_legs().orders;
        stop.orders.truncate(1);
        stop.orders[0].quantity = 1.0;
        stop.orders[0].price = price;
        stop
    }

    /// A review that changes the quantity of a saved stop loss from 1 to 2.
    fn reviewed_gtt_modify(saved: &Gtt) -> App {
        let mut app = test_app();
        app.list_contracts_for_test(&[("NSE", "INFY", 408_065)]);
        app.on_ws(TickerEvent::Connected);
        app.on_data(DataEvent::Gtts(Ok(vec![saved.clone()])));
        app.set_pane(PaneId::OrdersGtt);
        app.on_key(char_key('m'));
        app.on_ws(TickerEvent::Ticks(vec![ltp_tick(408_065, 1500.0)]));
        app.press(KeyCode::Up);
        app.press(KeyCode::Enter);
        render(&app, W, H);
        assert!(matches!(app.modals.last(), Some(Modal::Confirm(_))));
        app
    }

    fn gtt_issue(app: &App) -> String {
        let issue = &open_ticket_state(app).issue;
        issue.as_ref().expect("the ticket says why").message.clone()
    }

    #[tokio::test]
    async fn a_gtt_modify_does_not_undo_a_change_made_elsewhere() {
        let saved = stop_for(1450.0, 1445.0);
        let mut app = reviewed_gtt_modify(&saved);
        let mut same = saved.clone();
        same.updated_at = "2026-12-02T10:00:00".parse().ok();
        same.condition.last_price = 1490.0;
        app.on_data(DataEvent::Gtts(Ok(vec![same])));
        app.on_key(char_key('y'));
        assert!(app.pending_action, "nothing it overwrites has changed");

        let mut app = reviewed_gtt_modify(&saved);
        app.on_data(DataEvent::Gtts(Ok(vec![stop_for(1475.0, 1470.0)])));
        app.on_key(char_key('y'));
        assert!(!app.pending_action, "the old trigger was sent");
        let changed = "the GTT is SELL 1 CNC LIMIT @ 1470 trg 1475 now. \
                       Check your entries and review again";
        assert_eq!(gtt_issue(&app), changed);
        assert_eq!(open_ticket_state(&app).qty, "2", "an edit is kept");
        app.press(KeyCode::Enter);
        assert_eq!(gtt_issue(&app), changed, "nobody has seen it yet");
        for _ in 0..2 {
            render(&app, W, H);
            app.press(KeyCode::Enter);
        }
        assert!(app.pending_action, "the fresh review can be sent");
    }

    #[tokio::test]
    async fn an_older_gtt_refresh_cannot_hide_a_newer_change() {
        let saved = stop_for(1450.0, 1445.0);
        let mut app = reviewed_gtt_modify(&saved);
        let asked_at = std::time::Instant::now();
        let later = asked_at + std::time::Duration::from_millis(1);
        for (asked_at, gtt) in [(later, stop_for(1475.0, 1470.0)), (asked_at, saved)] {
            app.on_data(DataEvent::Refreshed {
                asked_at,
                book: Box::new(DataEvent::Gtts(Ok(vec![gtt]))),
            });
        }
        app.on_key(char_key('y'));
        assert!(!app.pending_action, "the older answer brought 1450 back");
        assert!(gtt_issue(&app).contains("trg 1475 now"));
    }

    fn read(asked_at: std::time::Instant, gtts: Result<Vec<Gtt>, String>) -> DataEvent {
        DataEvent::Refreshed {
            asked_at,
            book: Box::new(DataEvent::Gtts(gtts)),
        }
    }

    #[tokio::test]
    async fn a_failed_gtt_refresh_does_not_hide_an_older_answer() {
        let mut app = reviewed_gtt_modify(&stop_for(1450.0, 1445.0));
        let asked_at = std::time::Instant::now();
        let later = asked_at + std::time::Duration::from_millis(1);
        app.on_data(read(later, Err("503".into())));
        app.on_data(read(asked_at, Ok(vec![stop_for(1475.0, 1470.0)])));
        app.on_key(char_key('y'));
        assert!(!app.pending_action, "the old trigger was sent");
        assert!(gtt_issue(&app).contains("trg 1475 now"));
    }

    #[tokio::test]
    async fn a_gtt_changed_just_now_opens_only_after_a_refresh() {
        let saved = stop_for(1450.0, 1445.0);
        for reply in [Ok("42".to_string()), Err("timed out".to_string())] {
            let mut app = reviewed_gtt_modify(&saved);
            let before = std::time::Instant::now();
            app.on_key(char_key('y'));
            assert!(app.pending_action && app.modals.is_empty());
            let refused = |app: &mut App| {
                app.on_key(char_key('m'));
                assert!(app.modals.is_empty(), "the row is from before the change");
                assert!(app.visible_toast().unwrap().text.contains("still loading"));
            };
            refused(&mut app);
            app.on_data(DataEvent::GttModified(reply));
            refused(&mut app);
            app.on_data(read(before, Ok(vec![saved.clone()])));
            refused(&mut app);
            app.on_data(read(std::time::Instant::now(), Err("503".into())));
            refused(&mut app);
            let now = std::time::Instant::now();
            app.on_data(read(now, Ok(vec![stop_for(1475.0, 1470.0)])));
            app.on_key(char_key('m'));
            assert_eq!(open_ticket_state(&app).trigger, "1475.00");
        }
    }

    #[tokio::test]
    async fn a_gtt_that_the_ticket_can_no_longer_edit_is_not_modified() {
        let saved = stop_for(1450.0, 1445.0);
        let mut fired = saved.clone();
        fired.status = "triggered".into();
        let mut market = saved.clone();
        market.orders[0].order_type = "MARKET".into();
        let mut moved = saved.clone();
        moved.condition.exchange = "BSE".into();
        let mut trailing = saved.clone();
        trailing.trigger_type = "trailing-single".into();
        trailing.condition.trailing_points = vec![2.0];
        trailing.orders[0].transaction_type = "BUY".into();
        for (now, reason) in [
            (vec![moved], "is for BSE:INFY now"),
            (vec![fired], "triggered now"),
            (vec![market], "places a MARKET order"),
            (vec![trailing], "trailing BUY"),
            (Vec::new(), "not on your account"),
        ] {
            let mut app = reviewed_gtt_modify(&saved);
            app.on_data(DataEvent::Gtts(Ok(now)));
            for _ in 0..3 {
                render(&app, W, H);
                app.press(KeyCode::Enter);
                assert!(!app.pending_action, "{reason}");
                assert!(gtt_issue(&app).contains(reason), "{}", gtt_issue(&app));
            }
        }
    }

    #[test]
    fn a_gtts_terms_name_everything_a_modify_overwrites() {
        use crate::tui::ticket::gtt_terms;
        let mut oco = oco_with_uneven_legs();
        let base = gtt_terms(&oco);
        assert_eq!(base.matches(" / ").count(), 1, "{base}");
        oco.condition.trigger_values[1] += 1.0;
        let moved = gtt_terms(&oco);
        assert_ne!(moved, base);
        oco.trigger_type = "trailing-two-leg".into();
        oco.condition.trailing_points = vec![2.0];
        assert_eq!(gtt_terms(&oco), format!("{moved}, trailing by 2"));
    }

    #[tokio::test]
    async fn gtt_reopens_the_ticket_if_the_price_reaches_or_passes_the_trigger() {
        let server = httpmock::MockServer::start_async().await;
        for price in [1450.0, 1430.0] {
            let (mut app, _events) = mock_app(&server);
            review_stop(&mut app, Some(42));
            app.on_ws(TickerEvent::Ticks(vec![ltp_tick(408_065, price)]));
            app.press(KeyCode::Char('y'));
            assert!(!app.pending_action);
            let ticket = open_ticket_state(&app);
            assert_eq!(
                (
                    ticket.qty.as_str(),
                    ticket.price.as_str(),
                    ticket.trigger.as_str()
                ),
                ("10", "1445.00", "1450.00")
            );
            let text = screen(&app, 80, 16);
            assert!(text.contains("reached or crossed"), "{text}");

            app.press(KeyCode::Enter);
            let text = screen(&app, 80, 24);
            if price < 1450.0 {
                assert!(
                    text.contains("Product  CNC | LTP 1430 | Fires on a rise to 1450"),
                    "{text}"
                );
            } else {
                assert!(matches!(app.modals.last(), Some(Modal::Ticket(_))));
                assert!(
                    text.contains("! trigger cannot equal the LTP (1450)"),
                    "{text}"
                );
            }
        }
    }

    #[tokio::test]
    async fn gtt_waits_for_its_own_price_after_reconnect() {
        let server = httpmock::MockServer::start_async().await;
        let (mut app, _events) = mock_app(&server);
        review_stop(&mut app, None);
        app.on_ws(TickerEvent::Reconnecting {
            attempt: 1,
            delay: Duration::from_secs(1),
            reason: "connection lost".into(),
        });
        app.press(KeyCode::Enter);
        assert!(!app.pending_action);
        let text = screen(&app, 80, 16);
        assert!(text.contains("no live price"), "{text}");
        assert_eq!(
            app.live_ltp(408_065),
            Some(1500.0),
            "keep the display price"
        );
        app.on_ws(TickerEvent::Connected);
        app.on_ws(TickerEvent::Ticks(vec![
            ltp_tick(123, 1490.0),
            ltp_tick(408_065, 0.0),
        ]));
        app.press(KeyCode::Enter);
        assert!(
            open_ticket_state(&app)
                .issue
                .as_ref()
                .unwrap()
                .message
                .contains("no live price")
        );
        app.on_ws(TickerEvent::Ticks(vec![ltp_tick(408_065, 1490.0)]));
        app.press(KeyCode::Enter);
        assert!(matches!(app.modals.last(), Some(Modal::Confirm(_))));
    }

    #[tokio::test]
    async fn gtt_after_a_fatal_close_says_why_not_try_again() {
        let server = httpmock::MockServer::start_async().await;
        let (mut app, _events) = mock_app(&server);
        review_stop(&mut app, None);
        app.on_ws(TickerEvent::Closed(
            kiteconnect::CloseReason::HandshakeRejected("endpoint refused".to_string()),
        ));
        app.toasts.clear();
        app.press(KeyCode::Enter);
        assert!(!app.pending_action);
        assert!(matches!(app.modals.last(), Some(Modal::Confirm(_))));
        assert_eq!(app.toasts().back().unwrap().text, "endpoint refused");

        app.press(KeyCode::Esc);
        app.toasts.clear();
        app.press(KeyCode::Enter);
        assert_eq!(open_ticket_state(&app).issue, None);
        assert_eq!(app.toasts().back().unwrap().text, "endpoint refused");
    }

    fn buy_oco_with_uneven_legs() -> Gtt {
        let mut row = oco_with_uneven_legs();
        row.condition.exchange = "NFO".into();
        row.condition.tradingsymbol = "INFY26DECFUT".into();
        row.condition.trigger_values = vec![900.0, 1150.0];
        row.orders[0].price = 905.0;
        row.orders[0].quantity = 50.0;
        row.orders[1].price = 1155.0;
        row.orders[1].quantity = 100.0;
        for leg in &mut row.orders {
            leg.transaction_type = "BUY".into();
            leg.exchange = "NFO".into();
            leg.tradingsymbol = "INFY26DECFUT".into();
            leg.product = "NRML".into();
        }
        row
    }

    #[test]
    fn a_buy_oco_opens_with_its_upper_leg_as_the_stop_loss() {
        let mut app = test_app();
        app.instruments = Some(Arc::new(InstrumentStore::new(vec![master_inst(
            "NFO",
            "NFO",
            "INFY26DECFUT",
            408_065,
        )])));
        app.open_gtt_modify(&buy_oco_with_uneven_legs());
        let Some(Modal::Ticket(state)) = app.modals.last() else {
            panic!("expected modify ticket");
        };
        let parsed = |raw: &str| raw.parse::<f64>().unwrap();
        assert_eq!(
            (
                state.qty.as_str(),
                parsed(&state.price),
                parsed(&state.trigger)
            ),
            ("100", 1155.0, 1150.0),
            "stop loss section"
        );
        assert_eq!(
            (
                state.qty2.as_str(),
                parsed(&state.price2),
                parsed(&state.trigger2)
            ),
            ("50", 905.0, 900.0),
            "target section"
        );
        let confirm = crate::tui::ticket::build_confirm(state, Some(1000.0), 0).unwrap();
        assert!(matches!(confirm.action, PendingAction::ModifyGtt { .. }));
        let (_, _, orders) = gtt_wire_form(&confirm.action);
        let legs: Vec<(f64, f64)> = orders
            .as_array()
            .unwrap()
            .iter()
            .map(|leg| {
                (
                    leg["price"].as_f64().unwrap(),
                    leg["quantity"].as_f64().unwrap(),
                )
            })
            .collect();
        assert_eq!(legs, vec![(905.0, 50.0), (1155.0, 100.0)]);
    }

    fn oco_with_uneven_legs() -> Gtt {
        let mut row = crate::tui::data::test_models::gtt();
        row.id = 200_001;
        row.trigger_type = "two-leg".into();
        row.status = "active".into();
        row.condition = {
            let mut row = crate::tui::data::test_models::gtt_condition();
            row.exchange = "NSE".into();
            row.tradingsymbol = "INFY".into();
            row.trigger_values = vec![1000.0, 1150.0];
            row.last_price = 1100.0;
            row.trailing_points = Vec::new();
            row
        };
        let leg = |quantity: f64, price: f64| {
            let mut row = crate::tui::data::test_models::gtt_order();
            row.transaction_type = "SELL".into();
            row.quantity = quantity;
            row.price = price;
            row.product = "CNC".into();
            row
        };
        row.orders = vec![leg(100.0, 995.0), leg(50.0, 1155.0)];
        row
    }

    #[test]
    fn bse_gtt_modify_preserves_mtf_on_every_leg() {
        for (kind, count) in [("single", 1), ("two-leg", 2)] {
            let mut app = test_app();
            app.instruments = Some(Arc::new(InstrumentStore::new(vec![master_inst(
                "BSE", "BSE", "INFY", 1001,
            )])));
            let mut trigger = oco_with_uneven_legs();
            trigger.trigger_type = kind.into();
            trigger.condition.exchange = "BSE".into();
            trigger.condition.trigger_values.truncate(count);
            trigger.orders.truncate(count);
            for order in &mut trigger.orders {
                order.exchange = "BSE".into();
                order.product = "MTF".into();
            }

            app.open_gtt_modify(&trigger);
            let Some(Modal::Ticket(state)) = app.modals.last_mut() else {
                panic!("expected modify ticket");
            };
            assert_eq!(crate::tui::app::PRODUCTS[state.product], "MTF");
            state.trigger = "1010".into();

            app.on_ws(TickerEvent::Connected);
            app.on_ws(TickerEvent::Ticks(vec![ltp_tick(1001, 1100.0)]));
            app.press(KeyCode::Enter);
            let text = screen(&app, W, H);
            assert!(text.contains("Product  MTF"), "{text}");
            let Some(Modal::Confirm(confirm)) = app.modals.last() else {
                panic!("expected GTT review");
            };
            assert!(matches!(confirm.action, PendingAction::ModifyGtt { .. }));
            let (wire_kind, condition, orders) = gtt_wire_form(&confirm.action);
            assert_eq!(wire_kind, kind);
            assert_eq!(condition["trigger_values"][0], 1010.0);
            let legs = orders.as_array().unwrap();
            assert_eq!(legs.len(), count);
            for leg in legs {
                assert_eq!(leg["product"], "MTF");
            }
        }
    }

    #[test]
    fn oco_modify_keeps_each_legs_quantity() {
        let mut app = test_app();
        app.instruments = Some(Arc::new(InstrumentStore::new(vec![master_inst(
            "NSE", "NSE", "INFY", 408_065,
        )])));
        app.open_gtt_modify(&oco_with_uneven_legs());
        let Some(Modal::Ticket(state)) = app.modals.last_mut() else {
            panic!("expected modify ticket");
        };
        state.trigger = "1010".into();
        let confirm = crate::tui::ticket::build_confirm(state, Some(1100.0), 0).unwrap();
        assert!(matches!(confirm.action, PendingAction::ModifyGtt { .. }));
        let (_, _, orders) = gtt_wire_form(&confirm.action);
        let legs: Vec<(f64, f64)> = orders
            .as_array()
            .unwrap()
            .iter()
            .map(|leg| {
                (
                    leg["price"].as_f64().unwrap(),
                    leg["quantity"].as_f64().unwrap(),
                )
            })
            .collect();
        assert_eq!(legs, vec![(995.0, 100.0), (1155.0, 50.0)]);
        let review: Vec<String> = confirm
            .lines
            .iter()
            .map(|(k, v)| format!("{k} {v}"))
            .collect();
        assert!(review.iter().any(|line| line.contains("100")), "{review:?}");
        assert!(review.iter().any(|line| line.contains("50")), "{review:?}");
    }

    #[test]
    fn oco_delete_confirmation_names_both_legs() {
        let mut app = test_app();
        app.gtts = Some(vec![oco_with_uneven_legs()]);
        app.gtts_gen += 1;
        app.key_gtt(crossterm::event::KeyEvent::from(
            crossterm::event::KeyCode::Char('x'),
        ));
        let Some(Modal::Confirm(confirm)) = app.modals.last() else {
            panic!("expected delete confirmation");
        };
        let order = &confirm.lines.iter().find(|(k, _)| k == "Order").unwrap().1;
        assert_eq!(order, "SELL 100 @ 995 / SELL 50 @ 1155");
    }

    #[test]
    fn simplification_regression_exact_gtt_symbol_survives_normalized_aliases() {
        let mut app = crate::tui::app::test_support::test_app();
        let mut rows = (0..11)
            .map(|token| master_inst("NSE", "NSE", "NIFTY50", token))
            .collect::<Vec<_>>();
        rows.push(master_inst("NSE", "NSE", "NIFTY 50", 256_265));
        app.instruments = Some(Arc::new(InstrumentStore::new(rows)));
        assert_eq!(app.resolve_token("NSE", "NIFTY 50"), 256_265);
        assert_eq!(app.resolve_token("BSE", "NIFTY 50"), 0);
    }

    fn marking_app() -> App {
        let mut app = test_app();
        app.set_workspace(crate::tui::workspace::Preset::Orders);
        app.focus_pane_for_test(crate::tui::workspace::PaneId::OrdersGtt);
        app.on_data(DataEvent::Gtts(Ok(vec![
            gtt(11, "2026-07-22 10:00:00", "active", "INFY", "single"),
            gtt(12, "2026-07-21 10:00:00", "triggered", "TCS", "single"),
            gtt(13, "2026-07-20 10:00:00", "active", "SBIN", "two-leg"),
        ])));
        app
    }

    fn ctrl_a() -> KeyEvent {
        KeyEvent::new(KeyCode::Char('a'), crossterm::event::KeyModifiers::CONTROL)
    }

    #[test]
    fn marked_gtts_are_deleted_together_after_one_review() {
        let mut app = marking_app();
        app.on_key(char_key(' '));
        app.on_key(char_key('j'));
        app.on_key(char_key('j'));
        app.on_key(char_key(' '));
        assert!(app.is_gtt_marked(11) && app.is_gtt_marked(13));
        assert!(!app.is_gtt_marked(12));

        app.on_key(char_key('x'));
        let Some(Modal::Confirm(confirm)) = app.modals.pop() else {
            panic!("x with marks reviews the batch");
        };
        assert_eq!(confirm.title, "Delete 2 GTTs");
        assert_eq!(
            confirm.lines,
            vec![
                ("GTTs".to_string(), "2".to_string()),
                ("GTT".to_string(), "11 · NSE:INFY · active".to_string()),
                ("GTT".to_string(), "13 · NSE:SBIN · active".to_string()),
            ]
        );
        assert!(matches!(
            confirm.action,
            PendingAction::DeleteGtts { ref trigger_ids } if *trigger_ids == [11, 13]
        ));
    }

    #[test]
    fn ctrl_a_marks_every_gtt_and_then_clears_them() {
        let mut app = marking_app();
        app.on_key(ctrl_a());
        assert!([11, 12, 13].iter().all(|id| app.is_gtt_marked(*id)));
        app.on_key(ctrl_a());
        assert!(![11, 12, 13].iter().any(|id| app.is_gtt_marked(*id)));
        app.on_key(char_key('x'));
        let Some(Modal::Confirm(confirm)) = app.modals.pop() else {
            panic!("x without marks deletes the selected GTT");
        };
        assert!(matches!(
            confirm.action,
            PendingAction::DeleteGtt { trigger_id: 11 }
        ));
    }

    #[test]
    fn a_gtt_that_leaves_the_list_leaves_the_batch() {
        let mut app = marking_app();
        app.on_key(ctrl_a());
        app.on_data(DataEvent::Gtts(Ok(vec![gtt(
            13,
            "2026-07-20 10:00:00",
            "active",
            "SBIN",
            "two-leg",
        )])));
        assert!(!app.is_gtt_marked(11) && !app.is_gtt_marked(12));
        app.on_key(char_key('x'));
        let Some(Modal::Confirm(confirm)) = app.modals.pop() else {
            panic!("the remaining mark is reviewed");
        };
        assert!(matches!(
            confirm.action,
            PendingAction::DeleteGtts { ref trigger_ids } if *trigger_ids == [13]
        ));
        assert_eq!(confirm.title, "Delete 1 GTT");
    }

    #[test]
    fn marked_gtts_are_not_deleted_while_trading_is_disabled() {
        let mut app = marking_app();
        app.on_key(ctrl_a());
        app.ws_fatal = Some("access token expired".to_string());
        app.on_key(char_key('x'));
        assert!(app.modals.is_empty());
    }

    #[test]
    fn the_checkbox_column_appears_once_a_gtt_is_marked() {
        let mut app = marking_app();
        let before = screen(&app, W, H);
        assert!(!before.contains("SEL"), "{before}");
        app.on_key(char_key(' '));
        let after = screen(&app, W, H);
        assert!(after.contains("SEL"), "{after}");
        assert!(after.contains("[x]") && after.contains("[ ]"), "{after}");
    }

    #[tokio::test]
    async fn a_partly_failed_gtt_batch_is_reported_as_an_error() {
        let mut app = marking_app();
        app.on_data(DataEvent::GttsDeleted(crate::tui::data::BatchResult {
            done: vec![11],
            failures: vec![(12, "Trigger not found".into())],
        }));
        let toast = app.toasts().back().expect("a toast");
        assert_eq!(
            toast.text,
            "1 GTT deleted; 1 failed: 12 (Trigger not found)"
        );
        assert_eq!(toast.level, crate::tui::app::ToastLevel::Error);
    }
}
