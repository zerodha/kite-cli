use super::super::{App, Modal, Side, ToastLevel, cmp_desc};
use super::Book;
use crate::positions::{PositionGroup, PositionGrouping, PositionGroups};
use crate::tui::app::modals::products::allowed_products;
use crate::tui::data::{Position, position_has_pnl, position_live_pnl};
use crate::tui::pane_state::{self, PositionKey};
use crate::tui::settings;
use crate::tui::ticket::{Closing, ClosingRow, PositionConversionState};
use crate::tui::workspace::PaneId;
use crossterm::event::{KeyCode, KeyEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PositionsSort {
    #[default]
    Pnl,
    Qty,
    ChgPct,
    Symbol,
}

impl PositionsSort {
    pub const ALL: [Self; 4] = [Self::Pnl, Self::Qty, Self::ChgPct, Self::Symbol];

    pub(in crate::tui::app) fn next(self) -> Self {
        match self {
            PositionsSort::Pnl => PositionsSort::Qty,
            PositionsSort::Qty => PositionsSort::ChgPct,
            PositionsSort::ChgPct => PositionsSort::Symbol,
            PositionsSort::Symbol => PositionsSort::Pnl,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PositionsSort::Pnl => "P&L ▼",
            PositionsSort::Qty => "qty ▼",
            PositionsSort::ChgPct => "chg% ▼",
            PositionsSort::Symbol => "symbol ▲",
        }
    }
}

pub(in crate::tui::app) fn position_key(position: &Position) -> PositionKey {
    PositionKey {
        exchange: position.exchange.clone(),
        symbol: position.tradingsymbol.clone(),
        product: position.product.clone(),
    }
}

fn closing_side(position: &Position) -> Side {
    if position.quantity > 0 {
        Side::Sell
    } else {
        Side::Buy
    }
}

pub(in crate::tui::app) fn position_identity(position: &Position) -> String {
    format!(
        "position:{}:{}:{}",
        position.exchange, position.tradingsymbol, position.product
    )
}

/// The P&L the table shows, or `None` where it shows `N/A`.
fn shown_pnl(position: &Position, ltp: Option<f64>) -> Option<f64> {
    position_has_pnl(position).then(|| position_live_pnl(position, ltp))
}

pub fn positions_order(
    positions: &[Position],
    live: impl Fn(u32) -> Option<f64>,
    mode: PositionsSort,
) -> Vec<usize> {
    let mut order: Vec<usize> = (0..positions.len()).collect();
    match mode {
        PositionsSort::Symbol => {
            order.sort_by(|&a, &b| positions[a].tradingsymbol.cmp(&positions[b].tradingsymbol));
        }
        PositionsSort::Pnl => {
            let key =
                |p: &Position| shown_pnl(p, live(p.instrument_token)).unwrap_or(f64::NEG_INFINITY);
            let keys: Vec<f64> = positions.iter().map(key).collect();
            order.sort_by(|&a, &b| cmp_desc(keys[a], keys[b]));
        }
        PositionsSort::Qty => {
            order.sort_by(|&a, &b| {
                positions[b]
                    .quantity
                    .abs()
                    .cmp(&positions[a].quantity.abs())
                    .then_with(|| positions[a].tradingsymbol.cmp(&positions[b].tradingsymbol))
            });
        }
        PositionsSort::ChgPct => {
            let key = |p: &Position| -> f64 {
                let ltp = live(p.instrument_token).unwrap_or(p.last_price);
                crate::tui::data::position_change_pct(p, ltp).unwrap_or(f64::NEG_INFINITY)
            };
            let keys: Vec<f64> = positions.iter().map(key).collect();
            order.sort_by(|&a, &b| cmp_desc(keys[a], keys[b]));
        }
    }
    order
}

/// Moves each group's positions together, keeping their order from `order`.
/// The P&L sort ranks groups by their total and the symbol sort by name. The
/// other sorts rank a group by its first position. `Others` is always last.
fn grouped_order(
    mut order: Vec<usize>,
    groups: &PositionGroups,
    pnl: impl Fn(usize) -> Option<f64>,
    mode: PositionsSort,
) -> Vec<usize> {
    let of = |row: usize| groups.of(row).expect("every position has a group");
    let mut ranked: Vec<usize> = (0..groups.len()).collect();
    match mode {
        PositionsSort::Pnl => {
            let mut totals = vec![None; groups.len()];
            for &row in &order {
                if let Some(pnl) = pnl(row) {
                    *totals[of(row)].get_or_insert(0.0) += pnl;
                }
            }
            let key = |group: usize| totals[group].unwrap_or(f64::NEG_INFINITY);
            ranked.sort_by(|&a, &b| cmp_desc(key(a), key(b)));
        }
        PositionsSort::Symbol => {}
        PositionsSort::Qty | PositionsSort::ChgPct => {
            let mut first = vec![usize::MAX; groups.len()];
            for (at, &row) in order.iter().enumerate() {
                let group = of(row);
                first[group] = first[group].min(at);
            }
            ranked.sort_by_key(|&group| first[group]);
        }
    }
    ranked.sort_by_key(|&group| groups.is_others(group));
    let mut rank = vec![0; groups.len()];
    for (at, group) in ranked.into_iter().enumerate() {
        rank[group] = at;
    }
    order.sort_by_key(|&row| rank[of(row)]);
    order
}

pub(in crate::tui::app) const COLLAPSED: &str =
    "press U to expand the groups, then pick a position";

impl App {
    /// Rebuilds the groups after the positions, the instrument list or the
    /// grouping changed. The cursor stays on its position.
    pub(in crate::tui::app) fn regroup_positions(&mut self) {
        self.position_groups = match (self.positions_grouping, self.instruments.as_deref()) {
            (Some(grouping), Some(store)) => PositionGroups::new(
                &self
                    .positions_net()
                    .iter()
                    .map(|row| PositionGroup::of(store.by_token(row.instrument_token), grouping))
                    .collect::<Vec<_>>(),
            ),
            _ => PositionGroups::default(),
        };
        self.positions_gen += 1;
        self.reconcile_book(Book::Positions);
    }

    fn cycle_positions_grouping(&mut self) {
        self.positions_grouping = match self.positions_grouping {
            None => Some(PositionGrouping::Underlying),
            Some(PositionGrouping::Underlying) => Some(PositionGrouping::UnderlyingExpiry),
            Some(PositionGrouping::UnderlyingExpiry) => None,
        };
        if self.positions_grouping.is_none() {
            self.expand_positions();
        }
        self.regroup_positions();
        self.hit.borrow_mut().invalidate();
        if let Some(path) = self.settings_file()
            && let Err(err) = settings::save_positions_grouping(&path, self.positions_grouping)
        {
            self.toast(
                ToastLevel::Error,
                format!("grouping applied but not saved: {err}"),
            );
        }
    }

    pub fn positions_grouping_label(&self) -> Option<&'static str> {
        let grouping = self.positions_grouping?;
        Some(match grouping {
            _ if self.instruments.is_none() && self.instruments_error.is_some() => {
                "not grouped, no instrument list"
            }
            _ if self.instruments.is_none() => "not grouped, loading instruments",
            PositionGrouping::Underlying => "by underlying",
            PositionGrouping::UnderlyingExpiry => "by underlying & expiry",
        })
    }

    pub fn positions_pane_of(&self, pane: PaneId) -> Option<&pane_state::PositionsPane> {
        (pane == PaneId::PortfolioPositions).then_some(&self.books.portfolio_positions)
    }

    /// Whether Positions draws only group headers. No position is selected
    /// then, because none is on screen: the cursor marks a group.
    pub fn positions_collapsed(&self) -> bool {
        self.positions_groups_collapsed && !self.position_groups.is_empty()
    }

    fn toggle_positions_groups_collapsed(&mut self) {
        if self.position_groups.is_empty() {
            self.toast(ToastLevel::Info, "press u to group positions first");
            return;
        }
        if self.chart_panel_pane() == Some(PaneId::PortfolioPositions) {
            self.close_chart_panel();
        }
        self.positions_groups_collapsed = !self.positions_groups_collapsed;
        self.books.portfolio_positions.viewport().set(0);
        self.hit.borrow_mut().invalidate();
    }

    pub(in crate::tui::app) fn expand_positions(&mut self) {
        self.positions_groups_collapsed = false;
    }

    /// The row that starts the group `delta` groups away from the cursor's.
    pub(in crate::tui::app) fn positions_group_step(&self, delta: isize) -> usize {
        let order = self.positions_order_in(PaneId::PortfolioPositions);
        let starts: Vec<usize> = (0..order.len())
            .filter(|&row| {
                row == 0
                    || self.position_groups.of(order[row])
                        != self.position_groups.of(order[row - 1])
            })
            .collect();
        let row = self.pane_row(PaneId::PortfolioPositions);
        let group = starts.partition_point(|&start| start <= row).max(1) - 1;
        let target = group.saturating_add_signed(delta);
        starts
            .get(target)
            .or(starts.last())
            .copied()
            .unwrap_or_default()
    }

    pub(in crate::tui::app) fn key_positions(&mut self, pane: PaneId, key: KeyEvent) {
        if key.code == KeyCode::Char('u') {
            self.cycle_positions_grouping();
            return;
        }
        if key.code == KeyCode::Char('U') {
            self.toggle_positions_groups_collapsed();
            return;
        }
        if self.positions_collapsed()
            && matches!(key.code, KeyCode::Char('a' | 'b' | 'c' | 's' | 'x'))
        {
            self.toast(ToastLevel::Info, COLLAPSED);
            return;
        }
        let Some(position) = self.selected_position_in(pane).cloned() else {
            return;
        };
        match key.code {
            KeyCode::Char('c') => {
                if self.trading_disabled() {
                    return;
                }
                let lot_size = self
                    .instruments
                    .as_ref()
                    .and_then(|store| store.by_token(position.instrument_token))
                    .map(|instrument| instrument.lot_size)
                    .filter(|lot_size| *lot_size > 0);
                let Some(lot_size) = lot_size else {
                    self.toast(
                        ToastLevel::Info,
                        format!(
                            "a conversion needs the exact lot size, but {}",
                            self.instrument_missing_reason()
                        ),
                    );
                    return;
                };
                match PositionConversionState::new(&position, lot_size) {
                    Some(state) => self.modals.push(Modal::PositionConvert(Box::new(state))),
                    None => self.toast(
                        ToastLevel::Info,
                        "no DAY or OVERNIGHT quantity is available to convert",
                    ),
                }
            }

            KeyCode::Char('a') => self.open_alert_form(
                &position.exchange,
                &position.tradingsymbol,
                position.instrument_token,
                "",
            ),
            KeyCode::Char('b') => self.open_position_ticket(Side::Buy, position),
            KeyCode::Char('s') => self.open_position_ticket(Side::Sell, position),
            KeyCode::Char('x') if position.quantity == 0 => {
                self.toast(ToastLevel::Info, "this position is already closed");
            }
            KeyCode::Char('x') => self.open_position_ticket(closing_side(&position), position),
            _ => {}
        }
    }

    fn open_position_ticket(&mut self, side: Side, position: Position) {
        // The ticket swaps in another product when it cannot offer the
        // position's own, and that order would open a second position.
        if position.quantity != 0
            && !allowed_products(&position.exchange).contains(&position.product.as_str())
        {
            self.toast(
                ToastLevel::Info,
                format!(
                    "exit {} positions by cancelling their open order in Orders",
                    position.product
                ),
            );
            return;
        }
        let closes = position.quantity != 0 && side == closing_side(&position);
        let closing = Closing {
            row: ClosingRow::Position(position_key(&position)),
            side,
            quantity: position.quantity,
        };
        self.open_ticket(
            side,
            position.exchange,
            position.tradingsymbol,
            position.instrument_token,
            position.quantity.abs(),
            Some(&position.product),
        );
        if closes && let Some(Modal::Ticket(state)) = self.modals.last_mut() {
            state.closing = Some(closing);
        }
    }

    pub fn positions_order_in(&self, pane: PaneId) -> Vec<usize> {
        let Some(instance) = self.positions_pane_of(pane) else {
            return Vec::new();
        };
        let net = self.positions_net();
        let order = |sort| {
            let order = positions_order(net, |token| self.live_ltp(token), sort);
            if self.position_groups.is_empty() {
                return order;
            }
            let pnl = |row: usize| {
                let position = &net[row];
                shown_pnl(position, self.live_ltp(position.instrument_token))
            };
            grouped_order(order, &self.position_groups, pnl, sort)
        };
        match instance.sort() {
            PositionsSort::Symbol | PositionsSort::Qty => {
                instance.cached_order(self.positions_gen, order)
            }
            sort => order(sort),
        }
    }

    pub fn overview_positions_row(&self) -> usize {
        let natural = self.natural_positions_order();
        let net = self.positions_net();
        self.books
            .overview_positions
            .display_row(&natural, |i| net.get(i).map(position_key))
    }

    pub(in crate::tui::app) fn natural_positions_order(&self) -> Vec<usize> {
        (0..self.positions_net().len()).collect()
    }

    pub(in crate::tui::app) fn positions_net(&self) -> &[Position] {
        self.positions
            .as_ref()
            .map(|positions| positions.net.as_slice())
            .unwrap_or_default()
    }

    pub(in crate::tui::app) fn selected_position_in(&self, pane: PaneId) -> Option<&Position> {
        if self.positions_collapsed() {
            return None;
        }
        let instance = self.positions_pane_of(pane)?;
        let order = self.positions_order_in(pane);
        let net = self.positions_net();
        instance
            .target(&order, |i| net.get(i).map(position_key))
            .and_then(|natural| net.get(natural))
    }
}

#[cfg(test)]
pub(in crate::tui::app) mod tests {
    use super::super::super::test_support::{
        char_key, click, ltp_tick, master_inst, open_ticket_state, position, render, screen,
        scroll, test_app,
    };
    use super::super::super::{
        App, KeyCode, KeyEvent, KeyModifiers, Modal, PRODUCTS, PositionsSort, Side, TicketPrefs,
        segment_class,
    };
    use super::{position_key, positions_order};
    use crate::tui::data::{DataEvent, Position};
    use crate::tui::instruments::{Instrument, InstrumentStore};
    use crate::tui::pane_state::PositionsPane;
    use crate::tui::workspace::PaneId;
    use crate::tui::workspace::Preset;
    use kiteconnect::ticker::{Tick, TickerEvent};
    use std::sync::Arc;

    fn no_live(_token: u32) -> Option<f64> {
        None
    }

    #[test]
    fn positions_sort_pnl_desc_and_symbol_asc() {
        let ps = [
            position("BBB", 1, 10, 100.0, 50.0, 50.0),
            position("AAA", 2, 10, 300.0, 50.0, 50.0),
            position("CCC", 3, 10, -50.0, 50.0, 50.0),
        ];
        assert_eq!(
            positions_order(&ps, no_live, PositionsSort::Pnl),
            vec![1, 0, 2]
        );
        assert_eq!(
            positions_order(&ps, no_live, PositionsSort::Symbol),
            vec![1, 0, 2]
        );
    }

    #[test]
    fn a_position_whose_pnl_is_not_shown_sorts_last() {
        let mut unpriced = position("NO_AVG", 1, 10, 0.0, 50.0, 50.0);
        unpriced.average_price = 0.0;
        let ps = [
            unpriced,
            position("LOSS", 2, 10, -50.0, 50.0, 50.0),
            position("CLOSED", 3, 0, -10.0, 50.0, 50.0),
        ];
        assert_eq!(
            positions_order(&ps, no_live, PositionsSort::Pnl),
            vec![2, 1, 0]
        );
    }

    #[test]
    fn a_group_whose_pnl_is_not_shown_sorts_after_a_losing_group() {
        let mut app = grouped_app();
        let net = &mut app.positions.as_mut().unwrap().net;
        for position in net.iter_mut().filter(|p| p.tradingsymbol == "INFY") {
            position.pnl = -5_000.0;
        }
        let labels: Vec<String> = table(&app)
            .into_iter()
            .filter(|row| row.starts_with("Equity") || row.starts_with("NIFTY BANK"))
            .map(|row| row.split(" (").next().unwrap().to_string())
            .collect();
        assert_eq!(labels, ["Equity", "NIFTY BANK"]);
    }

    #[test]
    fn positions_sort_qty_groups_open_positions_by_absolute_size() {
        let ps = [
            position("SMALL", 1, -5, 0.0, 100.0, 100.0),
            position("CLOSED", 2, 0, 0.0, 100.0, 100.0),
            position("LARGE", 3, 20, 0.0, 100.0, 100.0),
        ];
        assert_eq!(
            positions_order(&ps, no_live, PositionsSort::Qty),
            vec![2, 0, 1]
        );
    }

    #[test]
    fn positions_sort_chg_pct_ranks_the_move_from_average_not_the_day_change() {
        let at = |symbol: &str, token: u32, qty: i64, avg: f64, last: f64, close: f64| {
            let mut row = position(symbol, token, qty, 0.0, last, close);
            row.average_price = avg;
            row
        };
        let ps = [
            at("FLAT_DAY", 1, 10, 100.0, 120.0, 120.0),
            at("CLOSED", 2, 0, 0.0, 50.0, 10.0),
            at("SHORT", 3, -10, 100.0, 90.0, 80.0),
            at("UP_DAY", 4, 10, 100.0, 105.0, 50.0),
        ];
        assert_eq!(
            positions_order(&ps, no_live, PositionsSort::ChgPct),
            vec![0, 3, 2, 1]
        );
    }

    pub(in crate::tui::app) fn positions_book_app() -> App {
        let mut app = test_app();
        app.set_pane(PaneId::PortfolioPositions);
        app.on_data(DataEvent::Positions(Ok({
            let mut row = crate::tui::data::test_models::positions();
            row.net = vec![
                position("AAA", 1, 10, 100.0, 100.0, 100.0),
                position("BBB", 2, 10, -50.0, 100.0, 100.0),
                position("CCC", 3, 10, 300.0, 100.0, 100.0),
            ];
            row
        })));
        app
    }

    fn press_on(key: char, exchange: &str, product: &str, quantity: i64) -> App {
        let mut app = test_app();
        app.list_contracts_for_test(&[(exchange, "HELD", 1)]);
        app.set_pane(PaneId::PortfolioPositions);
        app.ticket_prefs.insert(
            segment_class(exchange),
            TicketPrefs {
                product: 0,
                autoslice: false,
                order_type: kiteconnect::OrderType::Limit,
                validity: 0,
                validity_ttl: 0,
            },
        );
        app.on_data(DataEvent::Positions(Ok({
            let mut book = crate::tui::data::test_models::positions();
            let mut row = position("HELD", 1, quantity, 0.0, 100.0, 100.0);
            row.exchange = exchange.into();
            row.product = product.into();
            book.net = vec![row];
            book
        })));
        app.on_key(char_key(key));
        app
    }

    #[test]
    fn x_opens_the_opposite_side_for_the_whole_position() {
        for (exchange, product, quantity, side, qty) in [
            ("NFO", "NRML", 150, Side::Sell, "150"),
            ("NFO", "MIS", -60, Side::Buy, "60"),
            ("NSE", "MTF", 7, Side::Sell, "7"),
        ] {
            let app = press_on('x', exchange, product, quantity);
            let Some(Modal::Ticket(state)) = app.modals.last() else {
                panic!("{product} {quantity}: expected a ticket");
            };
            assert_eq!(state.side, side, "{product} {quantity}");
            assert_eq!(state.qty, qty);
            assert_eq!(PRODUCTS[state.product], product);
            assert!(!app.pending_action, "nothing is sent before the review");
        }
    }

    #[test]
    fn x_refuses_positions_a_ticket_cannot_close() {
        for (product, quantity, message) in [
            ("MIS", 0, "already closed"),
            ("CO", 10, "exit CO positions"),
            ("BO", -10, "exit BO positions"),
        ] {
            let app = press_on('x', "NSE", product, quantity);
            assert!(app.modals.is_empty(), "{product} {quantity} opened a modal");
            assert!(
                app.toasts()
                    .iter()
                    .any(|toast| toast.text.contains(message)),
                "{product} {quantity} said nothing"
            );
        }
    }

    #[test]
    fn b_and_s_refuse_an_open_position_whose_product_a_ticket_cannot_send() {
        for (key, product, quantity) in [('s', "CO", 10), ('b', "CO", -10), ('b', "BO", 10)] {
            let app = press_on(key, "NSE", product, quantity);
            assert!(app.modals.is_empty(), "{key} on {product} opened a modal");
            assert!(
                app.toasts()
                    .iter()
                    .any(|toast| toast.text.contains("cancelling their open order")),
                "{key} on {product} said nothing"
            );
        }
        for (product, quantity) in [("MIS", 10), ("CNC", 0), ("CO", 0)] {
            let app = press_on('s', "NSE", product, quantity);
            assert!(
                matches!(app.modals.last(), Some(Modal::Ticket(_))),
                "{product} {quantity} can still be traded"
            );
        }
    }

    #[test]
    fn two_positions_instances_keep_their_own_sort_and_selection() {
        let app = positions_book_app();
        let net = app.positions_net();
        let symbol_of = |pane: &PositionsPane| {
            let order = positions_order(net, |token| app.live_ltp(token), pane.sort());
            pane.target(&order, |i| net.get(i).map(position_key))
                .map(|natural| net[natural].tradingsymbol.clone())
        };
        let order_for =
            |pane: &PositionsPane| positions_order(net, |token| app.live_ltp(token), pane.sort());

        let mut by_pnl = PositionsPane::default();
        let mut by_symbol = PositionsPane::default();
        by_symbol.set_sort(PositionsSort::Symbol);
        assert_eq!(order_for(&by_pnl), vec![2, 0, 1], "CCC, AAA, BBB");
        assert_eq!(order_for(&by_symbol), vec![0, 1, 2], "AAA, BBB, CCC");

        by_pnl.select(1, &order_for(&by_pnl), |i| net.get(i).map(position_key));
        by_symbol.select(1, &order_for(&by_symbol), |i| net.get(i).map(position_key));
        assert_eq!(symbol_of(&by_pnl).as_deref(), Some("AAA"));
        assert_eq!(symbol_of(&by_symbol).as_deref(), Some("BBB"));

        by_pnl.set_sort(PositionsSort::Qty);
        assert_eq!(by_symbol.sort(), PositionsSort::Symbol);
        assert_eq!(symbol_of(&by_symbol).as_deref(), Some("BBB"));

        by_symbol.step(1, &order_for(&by_symbol), |i| net.get(i).map(position_key));
        assert_eq!(symbol_of(&by_symbol).as_deref(), Some("CCC"));
        assert_eq!(symbol_of(&by_pnl).as_deref(), Some("AAA"));
    }

    #[test]
    fn the_overview_snapshot_and_the_positions_table_select_independently() {
        let mut app = positions_book_app();

        app.set_selection(2);
        assert_eq!(
            app.selected_position_in(PaneId::PortfolioPositions)
                .map(|p| p.tradingsymbol.clone()),
            Some("BBB".to_string())
        );

        app.set_workspace(Preset::Overview);
        app.set_selection(1);
        assert_eq!(app.pane_row(app.focused_pane()), 1, "natural row BBB");

        app.set_pane(PaneId::PortfolioPositions);
        assert_eq!(
            app.selected_position_in(PaneId::PortfolioPositions)
                .map(|p| p.tradingsymbol.clone()),
            Some("BBB".to_string()),
            "the full table kept its own cursor"
        );
        app.set_selection(0);
        app.set_workspace(Preset::Overview);
        assert_eq!(
            app.pane_row(app.focused_pane()),
            1,
            "and moving the full table did not move the snapshot"
        );
    }

    #[test]
    fn positions_display_order_pnl_sort_is_never_served_stale() {
        let mut app = test_app();
        let position = |token: u32, avg: f64| {
            let mut row = crate::tui::data::test_models::position();
            row.tradingsymbol = "INFY".into();
            row.exchange = "NSE".into();
            row.instrument_token = token;
            row.product = "CNC".into();
            row.overnight_quantity = 0;
            row.day_buy_quantity = 0;
            row.day_sell_quantity = 0;
            row.quantity = 1;
            row.average_price = avg;
            row.last_price = avg;
            row.close_price = avg;
            row.pnl = 0.0;
            row.realised = 0.0;
            row.multiplier = 1.0;
            row
        };
        app.positions = Some({
            let mut row = crate::tui::data::test_models::positions();
            row.net = vec![position(1, 100.0), position(2, 100.0)];
            row
        });
        assert_eq!(app.books.portfolio_positions.sort(), PositionsSort::Pnl);

        app.ticks.insert(2, {
            let mut value = Tick::default();
            value.instrument_token = 2;
            value.last_price = Some(200.0);
            value
        });
        assert_eq!(
            app.positions_order_in(PaneId::PortfolioPositions),
            vec![1, 0],
            "live tick must reorder Pnl sort without any cache invalidation hook firing"
        );
    }

    const UNDERLYING_ORDER: [&str; 7] = [
        "CRUDEOIL25JULFUT",
        "NIFTY25JULFUT",
        "NIFTY2571725000CE",
        "NIFTY2571725000PE",
        "INFY",
        "BANKNIFTY25AUGFUT",
        "EXPIRED25JULFUT",
    ];

    fn contract(exchange: &str, name: &str, symbol: &str, token: u32) -> Instrument {
        let mut inst = master_inst(exchange, exchange, symbol, token);
        inst.name = name.into();
        inst
    }

    fn master() -> DataEvent {
        DataEvent::Instruments(Ok(Arc::new(InstrumentStore::new(vec![
            contract("NFO", "NIFTY", "NIFTY2571725000CE", 1),
            contract("NFO", "NIFTY", "NIFTY2571725000PE", 2),
            contract("NFO", "NIFTY", "NIFTY25JULFUT", 3),
            contract("NFO", "BANKNIFTY", "BANKNIFTY25AUGFUT", 4),
            contract("MCX", "CRUDEOIL", "CRUDEOIL25JULFUT", 5),
            contract("NSE", "INFOSYS", "INFY", 6),
            contract("NFO", "ACC", "ACC25JULFUT", 8),
        ]))))
    }

    fn held(exchange: &str, symbol: &str, token: u32, quantity: i64, pnl: f64) -> Position {
        let mut row = position(symbol, token, quantity, pnl, 110.0, 100.0);
        row.exchange = exchange.into();
        row.product = if exchange == "NSE" { "MIS" } else { "NRML" }.into();
        row.overnight_quantity = quantity;
        row.m2m = pnl / 10.0;
        row
    }

    fn book() -> Vec<Position> {
        let mut unpriced = held("NFO", "BANKNIFTY25AUGFUT", 4, 35, 0.0);
        unpriced.average_price = 0.0;
        vec![
            held("NSE", "INFY", 6, 10, 40.0),
            held("NFO", "NIFTY2571725000CE", 1, 75, 100.0),
            held("NFO", "EXPIRED25JULFUT", 7, 25, 9_000.0),
            held("NFO", "NIFTY2571725000PE", 2, -150, -250.0),
            unpriced,
            held("MCX", "CRUDEOIL25JULFUT", 5, 100, 700.0),
            held("NFO", "NIFTY25JULFUT", 3, 225, 400.0),
        ]
    }

    fn load(app: &mut App, net: Vec<Position>) {
        let mut data = crate::tui::data::test_models::positions();
        data.net = net;
        app.on_data(DataEvent::Positions(Ok(data)));
    }

    fn grouped_app() -> App {
        let mut app = test_app();
        app.set_pane(PaneId::PortfolioPositions);
        load(&mut app, book());
        app.on_data(master());
        app.on_key(char_key('u'));
        app
    }

    /// The highlighted line of the frame the user sees.
    fn highlighted(app: &App) -> String {
        let text = screen(app, 120, 24);
        let mut lines = text.lines().filter(|line| line.contains('▶'));
        let line = lines.next().expect("a row is highlighted").to_owned();
        assert_eq!(lines.next(), None, "one row is highlighted");
        line
    }

    /// Presses `x` and `c` and checks both forms are for `symbol`.
    fn assert_actions_target(app: &mut App, symbol: &str, context: &str) {
        let line = highlighted(app);
        assert!(line.contains(symbol), "{context}: {symbol} vs {line:?}");
        let (side, quantity) = match symbol {
            "INFY" => (Side::Sell, "10"),
            "NIFTY2571725000CE" => (Side::Sell, "75"),
            "NIFTY2571725000PE" => (Side::Buy, "150"),
            "NIFTY25JULFUT" => (Side::Sell, "225"),
            "BANKNIFTY25AUGFUT" => (Side::Sell, "35"),
            "CRUDEOIL25JULFUT" => (Side::Sell, "100"),
            "EXPIRED25JULFUT" => (Side::Sell, "25"),
            other => panic!("{other} is not in the book"),
        };
        app.on_key(char_key('x'));
        if symbol == "EXPIRED25JULFUT" {
            assert!(app.modals.is_empty(), "{context}: it is not in the list");
        } else {
            let ticket = open_ticket_state(app);
            assert_eq!(
                (
                    ticket.tradingsymbol.as_str(),
                    ticket.side,
                    ticket.qty.as_str()
                ),
                (symbol, side, quantity),
                "{context}"
            );
        }
        app.modals.clear();

        app.on_key(char_key('c'));
        match app.modals.last() {
            Some(Modal::PositionConvert(form)) => assert_eq!(
                (form.tradingsymbol.as_str(), form.qty.as_str()),
                (symbol, quantity),
                "{context}"
            ),
            None => assert_eq!(symbol, "EXPIRED25JULFUT", "{context}: no conversion form"),
            other => panic!("{context}: {other:?}"),
        }
        app.modals.clear();
    }

    fn drawn_symbols(app: &App) -> Vec<String> {
        app.positions_order_in(PaneId::PortfolioPositions)
            .into_iter()
            .map(|i| app.positions_net()[i].tradingsymbol.clone())
            .collect()
    }

    #[test]
    fn grouped_actions_follow_the_highlight_through_every_sort_and_mode() {
        let mut app = grouped_app();
        for mode in ["by underlying", "by underlying & expiry"] {
            for _ in 0..4 {
                app.on_key(char_key('S'));
                let context = format!("{mode}, {:?}", app.books.portfolio_positions.sort());
                app.on_key(char_key('g'));
                for symbol in drawn_symbols(&app) {
                    assert_actions_target(&mut app, &symbol, &context);
                    app.on_key(char_key('j'));
                }
                for symbol in drawn_symbols(&app).iter().rev() {
                    assert_actions_target(&mut app, symbol, &context);
                    app.on_key(char_key('k'));
                }
            }
            app.on_key(char_key('u'));
        }
        assert!(
            app.position_groups.is_empty(),
            "the third press turns it off"
        );
    }

    #[test]
    fn a_grouped_selection_survives_a_sort_and_a_refresh_that_changes_the_rows() {
        let mut app = grouped_app();
        app.on_key(char_key('u'));
        app.on_key(char_key('g'));
        app.on_key(char_key('j'));
        app.on_key(char_key('j'));
        assert_actions_target(&mut app, "INFY", "before the refresh");
        app.on_key(char_key('S'));
        assert_actions_target(&mut app, "INFY", "after the sort");

        let mut net = book();
        net.retain(|row| row.tradingsymbol != "CRUDEOIL25JULFUT");
        net.insert(0, held("NFO", "ACC25JULFUT", 8, 5_000, 5_000.0));
        load(&mut app, net);
        assert_eq!(drawn_symbols(&app)[0], "ACC25JULFUT");
        assert_actions_target(&mut app, "INFY", "after the refresh");

        let mut net = book();
        net.retain(|row| row.tradingsymbol != "INFY");
        load(&mut app, net);
        for key in ['x', 'b', 's', 'c', 'a'] {
            app.on_key(char_key(key));
            assert!(app.modals.is_empty(), "{key} acted on a neighbour");
        }
    }

    #[test]
    fn a_tick_that_moves_a_group_leaves_the_highlight_on_its_position() {
        for (selected, row_before, row_after) in [("INFY", 4, 0), ("NIFTY25JULFUT", 1, 2)] {
            let mut app = grouped_app();
            app.set_selection(row_before);
            assert_actions_target(&mut app, selected, "before the tick");

            // Equity goes from +40 to +1,940, past CRUDEOIL and NIFTY 50.
            app.on_ws(TickerEvent::Ticks(vec![ltp_tick(6, 300.0)]));
            assert_eq!(
                drawn_symbols(&app)[..3],
                ["INFY", "CRUDEOIL25JULFUT", "NIFTY25JULFUT"]
            );
            assert_eq!(app.pane_row(PaneId::PortfolioPositions), row_after);
            assert_actions_target(&mut app, selected, "after the tick");
        }
    }

    #[test]
    fn clicks_and_the_wheel_pick_the_drawn_position_and_never_a_header() {
        // The table scrolls at the smaller height.
        for height in [24, 11] {
            let mut app = grouped_app();
            let (mut positions, mut headers) = (0, 0);
            for selected in (0..UNDERLYING_ORDER.len()).rev() {
                for row in 4..height - 2 {
                    app.set_selection(selected);
                    let text = screen(&app, 120, height);
                    let line = text.lines().nth(usize::from(row)).unwrap();
                    let symbol = UNDERLYING_ORDER
                        .into_iter()
                        .find(|symbol| line.contains(&format!(":{symbol}")));
                    click(&mut app, 120, height, 10, row);
                    if let Some(symbol) = symbol {
                        assert_actions_target(&mut app, symbol, line);
                        positions += 1;
                    } else {
                        assert_eq!(app.pane_row(PaneId::PortfolioPositions), selected, "{line}");
                        headers += usize::from(line.contains(')'));
                    }
                }
            }
            assert!(positions > 0 && headers > 0, "{height} drew both kinds");

            app.on_key(char_key('g'));
            scroll(&mut app, 120, height, 10, 4, true);
            assert_actions_target(&mut app, "NIFTY25JULFUT", "one wheel step on a header");
        }
    }

    #[test]
    fn scrolling_back_to_a_groups_first_position_shows_its_header() {
        let mut app = grouped_app();
        app.on_key(char_key('G'));
        render(&app, 80, 11);
        for _ in 0..UNDERLYING_ORDER.len() {
            app.on_key(char_key('k'));
            render(&app, 80, 11);
        }
        assert!(screen(&app, 80, 11).contains("CRUDEOIL (1)"));
    }

    fn table(app: &App) -> Vec<String> {
        screen(app, 80, 24)
            .lines()
            .skip(2)
            .take(15)
            .map(|line| line.trim_matches(['│', '║', ' ']).to_owned())
            .collect()
    }

    #[test]
    fn grouping_waits_for_the_instrument_list() {
        let mut app = test_app();
        app.set_pane(PaneId::PortfolioPositions);
        load(&mut app, book());
        app.on_key(char_key('u'));
        assert_eq!(drawn_symbols(&app)[0], "EXPIRED25JULFUT", "still by P&L");
        assert!(
            table(&app)[0].contains("Positions · not grouped, loading instruments"),
            "{:?}",
            table(&app)[0]
        );
        assert!(highlighted(&app).contains("EXPIRED25JULFUT"));
        app.on_key(char_key('x'));
        assert!(app.modals.is_empty(), "the lot size is not known yet");

        app.on_data(master());
        assert!(table(&app)[0].contains("Positions · by underlying"));
        assert_eq!(drawn_symbols(&app), UNDERLYING_ORDER);
        assert_actions_target(&mut app, "EXPIRED25JULFUT", "the cursor kept its position");
    }

    #[test]
    fn the_grouping_key_saves_the_choice() {
        let path = std::env::temp_dir().join(format!("kite-grouping-{}.json", std::process::id()));
        let mut app = test_app();
        app.settings_path = Some(path.clone());
        app.set_pane(PaneId::PortfolioPositions);
        for expected in ["underlying", "underlying_expiry", "none"] {
            app.on_key(char_key('u'));
            let saved: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(saved["positions_grouping"], expected);
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn both_modes_draw_a_header_with_live_totals_above_each_group() {
        let mut app = grouped_app();
        app.ticks.insert(1, ltp_tick(1, 112.0));
        assert_eq!(
            table(&app),
            [
                "┌ > Positions · by underlying ───────────────────────────────────── +3 hidden ─┐",
                "SYMBOL          PROD       QTY         AVG         LTP        P&L ▼     CHG%",
                "CRUDEOIL (1)                                                +700.00",
                "MCX:CRUDEOIL25… NRML       100      100.00      110.00      +700.00  +10.00%",
                "NIFTY 50 (3)                                                +400.00",
                "NFO:NIFTY25JUL… NRML       225      100.00      110.00      +400.00  +10.00%",
                "NFO:NIFTY25717… NRML        75      100.00      112.00      +250.00  +12.00%",
                "NFO:NIFTY25717… NRML      -150      100.00      110.00      -250.00  +10.00%",
                "Equity (1)                                                   +40.00",
                "NSE:INFY        MIS         10      100.00      110.00       +40.00  +10.00%",
                "NIFTY BANK (1)                                                  N/A",
                "NFO:BANKNIFTY2… NRML        35        0.00      110.00          N/A        .",
                "Others (1)                                                +9,000.00",
                "▶ NFO:EXPIRED25J… NRML        25      100.00      110.00    +9,000.00  +10.00%",
                "",
            ]
        );
        let wide = screen(&app, 160, 24);
        let header = wide.lines().find(|line| line.contains("NIFTY 50")).unwrap();
        let cells: Vec<&str> = header.split_whitespace().collect();
        assert_eq!(
            cells,
            ["│", "NIFTY", "50", "(3)", "+400.00", "+175.00", "│"]
        );

        app.on_key(char_key('u'));
        assert_eq!(
            table(&app),
            [
                "┌ > Positions · by underlying & expiry ──────────────────────────── +3 hidden ─┐",
                "SYMBOL          PROD       QTY         AVG         LTP        P&L ▼     CHG%",
                "CRUDEOIL - Jul 25 (1)                                       +700.00",
                "MCX:CRUDEOIL25… NRML       100      100.00      110.00      +700.00  +10.00%",
                "NIFTY 50 - Jul 25 (1)                                       +400.00",
                "NFO:NIFTY25JUL… NRML       225      100.00      110.00      +400.00  +10.00%",
                "Equity (1)                                                   +40.00",
                "NSE:INFY        MIS         10      100.00      110.00       +40.00  +10.00%",
                "NIFTY 50 - 17 Jul (2)                                         +0.00",
                "NFO:NIFTY25717… NRML        75      100.00      112.00      +250.00  +12.00%",
                "NFO:NIFTY25717… NRML      -150      100.00      110.00      -250.00  +10.00%",
                "NIFTY BANK - Aug 25 (1)                                         N/A",
                "NFO:BANKNIFTY2… NRML        35        0.00      110.00          N/A        .",
                "Others (1)                                                +9,000.00",
                "▶ NFO:EXPIRED25J… NRML        25      100.00      110.00    +9,000.00  +10.00%",
            ]
        );
    }

    #[test]
    fn shift_u_collapses_and_expands_position_groups() {
        let mut app = grouped_app();
        app.ticks.insert(1, ltp_tick(1, 112.0));
        let expanded = table(&app);
        assert_eq!(expanded.len(), 15);

        app.on_key(char_key('U'));
        assert!(app.positions_collapsed());
        let collapsed = table(&app);
        assert!(collapsed.iter().any(|row| row.contains("▸ NIFTY 50 (3)")));
        assert!(collapsed.iter().any(|row| row.contains("+400.00")));
        assert!(!collapsed.iter().any(|row| row.contains("NFO:NIFTY25JUL")));

        app.on_key(char_key('u'));
        assert!(app.positions_collapsed());
        let collapsed_expiry = table(&app);
        assert!(
            collapsed_expiry
                .iter()
                .any(|row| row.contains("▸ NIFTY 50 - 17 Jul (2)"))
        );
        assert!(
            !collapsed_expiry
                .iter()
                .any(|row| row.contains("NFO:NIFTY25717"))
        );

        app.on_key(char_key('U'));
        assert!(!app.positions_collapsed());
        assert!(table(&app).iter().any(|row| row.contains("NFO:NIFTY25717")));

        // Turning grouping off resets collapsed state.
        app.on_key(char_key('U'));
        assert!(app.positions_collapsed());
        app.on_key(char_key('u'));
        assert!(!app.positions_collapsed());
    }

    #[tokio::test]
    async fn keys_never_act_on_a_position_hidden_by_a_collapsed_group() {
        let mut app = grouped_app();
        app.on_key(char_key('U'));
        for key in ['b', 's', 'x', 'c', 'a'] {
            app.on_key(char_key(key));
            assert!(app.modals.is_empty(), "{key} opened a form");
            let toast = app.toasts.back().expect("a toast says why");
            assert!(toast.text.contains("press U"), "{key}: {}", toast.text);
        }
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.chart_panel_pane(), None);
        app.on_key(char_key('n'));
        assert!(
            matches!(app.modals.last(), Some(Modal::Notes(state)) if state.attach.is_none()),
            "a note attaches no hidden position"
        );
    }

    #[test]
    fn the_cursor_of_a_collapsed_table_moves_between_groups() {
        let mut app = grouped_app();
        app.on_key(char_key('U'));
        app.on_key(char_key('g'));
        let mut seen = vec![highlighted(&app)];
        for _ in 1..app.position_groups.len() {
            app.on_key(char_key('j'));
            seen.push(highlighted(&app));
        }
        let headers: Vec<String> = screen(&app, 120, 24)
            .lines()
            .filter(|line| line.contains("▸ "))
            .map(|line| line.replace('▶', " "))
            .collect();
        let seen: Vec<String> = seen.iter().map(|line| line.replace('▶', " ")).collect();
        assert_eq!(seen, headers);

        let last = highlighted(&app);
        app.on_key(char_key('j'));
        assert_eq!(highlighted(&app), last);
        app.on_key(char_key('k'));
        assert_eq!(highlighted(&app).replace('▶', " "), seen[seen.len() - 2]);

        render(&app, 120, 24);
        let (x, y) = screen(&app, 120, 24)
            .lines()
            .enumerate()
            .find_map(|(y, line)| line.contains("▸ NIFTY 50 (").then_some((6, y)))
            .expect("the header is drawn");
        click(&mut app, 120, 24, x, u16::try_from(y).unwrap());
        assert!(highlighted(&app).contains("▸ NIFTY 50 ("));
        app.on_key(char_key('U'));
        assert!(highlighted(&app).contains("NIFTY25"));
    }

    #[test]
    fn collapsing_a_scrolled_table_shows_every_group_that_fits() {
        let mut app = grouped_app();
        app.on_key(char_key('G'));
        render(&app, 120, 14);
        app.on_key(char_key('U'));
        let text = screen(&app, 120, 24);
        assert_eq!(
            text.matches("▸ ").count(),
            app.position_groups.len(),
            "{text}"
        );
    }

    #[test]
    fn shift_u_without_groups_says_how_to_make_them() {
        let mut app = grouped_app();
        app.on_key(char_key('u'));
        app.on_key(char_key('u'));
        app.on_key(char_key('U'));
        assert!(!app.positions_collapsed());
        let toast = app.toasts.back().expect("a toast");
        assert!(toast.text.contains("press u"), "{}", toast.text);
    }
}
