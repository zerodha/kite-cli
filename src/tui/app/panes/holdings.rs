use super::super::{App, Modal, Side, ToastLevel, cmp_desc};
use super::Book;
use crate::tui::data::{self, Holding};

use crate::tui::pane_state::{self, HoldingKey};
use crate::tui::ticket::{Closing, ClosingRow, ConfirmState, PendingAction};
use crate::tui::workspace::PaneId;
use crossterm::event::{KeyCode, KeyEvent};
use std::borrow::Cow;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HoldingsSort {
    #[default]
    ChgPct,
    PnlAbs,
    Value,
    DayPct,
    Symbol,
}

impl HoldingsSort {
    pub const ALL: [Self; 5] = [
        Self::ChgPct,
        Self::PnlAbs,
        Self::Value,
        Self::DayPct,
        Self::Symbol,
    ];

    pub(in crate::tui::app) fn next(self) -> Self {
        match self {
            HoldingsSort::ChgPct => HoldingsSort::PnlAbs,
            HoldingsSort::PnlAbs => HoldingsSort::Value,
            HoldingsSort::Value => HoldingsSort::DayPct,
            HoldingsSort::DayPct => HoldingsSort::Symbol,
            HoldingsSort::Symbol => HoldingsSort::ChgPct,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            HoldingsSort::ChgPct => "chg% ▼",
            HoldingsSort::PnlAbs => "P&L ▼",
            HoldingsSort::Value => "value ▼",
            HoldingsSort::DayPct => "day% ▼",
            HoldingsSort::Symbol => "symbol ▲",
        }
    }
}

pub(in crate::tui::app) fn holding_key(holding: &Holding) -> HoldingKey {
    HoldingKey {
        exchange: holding.exchange.clone(),
        symbol: holding.tradingsymbol.clone(),
    }
}

/// What a SELL from Holdings can sell of the row, from its MTF part or the rest.
pub(in crate::tui::app) fn holding_sell_quantity(holding: &Holding, mtf: bool) -> i64 {
    if mtf {
        holding.mtf.as_ref().map_or(0, |mtf| mtf.quantity)
    } else {
        data::holding_free_quantity(holding)
    }
}

/// What a SELL of the row closes, as the row is now.
fn holding_closing(holding: &Holding) -> Closing {
    Closing {
        row: ClosingRow::Holding {
            key: holding_key(holding),
            free: holding_sell_quantity(holding, false),
            pledged: holding.collateral_quantity,
            mtf: holding_sell_quantity(holding, true),
        },
        side: Side::Sell,
    }
}

pub(in crate::tui::app) fn holding_identity(holding: &Holding) -> String {
    format!("holding:{}:{}", holding.exchange, holding.tradingsymbol)
}

pub fn holdings_order(
    holdings: &[Holding],
    live: impl Fn(u32) -> Option<f64>,
    mode: HoldingsSort,
) -> Vec<usize> {
    let mut order: Vec<usize> = (0..holdings.len()).collect();
    if mode == HoldingsSort::Symbol {
        order.sort_by(|&a, &b| holdings[a].tradingsymbol.cmp(&holdings[b].tradingsymbol));
    } else {
        let key = |h: &Holding| -> f64 {
            let ltp = live(h.instrument_token).unwrap_or(h.last_price);
            #[expect(
                clippy::cast_precision_loss,
                reason = "display sorting uses the same approximate quantity as the rendered value"
            )]
            let qty = crate::tui::data::holding_total_quantity(h) as f64;
            let has_pnl = crate::tui::data::holding_has_pnl(h, Some(ltp));
            match mode {
                HoldingsSort::PnlAbs if has_pnl => crate::tui::data::holding_live_pnl(h, Some(ltp)),
                HoldingsSort::Value => ltp * qty,

                HoldingsSort::ChgPct if has_pnl && qty != 0.0 && h.average_price > 0.0 => {
                    (ltp - h.average_price) / h.average_price * 100.0
                }
                HoldingsSort::DayPct => {
                    crate::tui::data::holding_day_pct(h, Some(ltp)).unwrap_or(f64::NEG_INFINITY)
                }
                _ => f64::NEG_INFINITY,
            }
        };
        let keys: Vec<f64> = holdings.iter().map(key).collect();
        order.sort_by(|&a, &b| cmp_desc(keys[a], keys[b]));
    }
    order
}

pub fn overview_holdings_order(
    holdings: &[Holding],
    live: impl Fn(u32) -> Option<f64>,
) -> Vec<usize> {
    let mut order: Vec<usize> = (0..holdings.len()).collect();
    #[expect(
        clippy::cast_precision_loss,
        reason = "display sorting uses the same approximate quantity as the rendered value"
    )]
    let value = |h: &Holding| {
        live(h.instrument_token).unwrap_or(h.last_price)
            * crate::tui::data::holding_total_quantity(h) as f64
    };
    let values: Vec<f64> = holdings.iter().map(value).collect();
    order.sort_by(|&a, &b| cmp_desc(values[a], values[b]));
    order
}

impl App {
    pub fn holdings_pane_of(&self, pane: PaneId) -> Option<&pane_state::HoldingsPane> {
        (pane == PaneId::PortfolioHoldings).then_some(&self.books.portfolio_holdings)
    }

    pub fn holdings_mtf(&self) -> bool {
        self.holdings_mtf
    }

    /// The holding as Portfolio Holdings lists it. `None` when the MTF filter
    /// hides it.
    pub fn listed_holding<'a>(&self, holding: &'a Holding) -> Option<Cow<'a, Holding>> {
        if self.holdings_mtf {
            data::holding_mtf_part(holding).map(Cow::Owned)
        } else {
            Some(Cow::Borrowed(holding))
        }
    }

    pub(in crate::tui::app) fn set_holdings_mtf(&mut self, mtf: bool) {
        self.holdings_mtf = mtf;
        self.holdings_gen += 1;
        self.reconcile_book(Book::Holdings);
        if self
            .selected_holding_in(PaneId::PortfolioHoldings)
            .is_none()
        {
            self.set_selection_in(PaneId::PortfolioHoldings, 0);
        }
        self.hit.borrow_mut().invalidate();
    }

    pub fn holdings_authorisation_available(&self) -> bool {
        self.profile
            .as_ref()
            .is_some_and(crate::tui::data::profile_requires_holdings_authorisation)
    }

    /// Says so when the row has no shares left to sell. Kite can sell pledged
    /// shares, so they count, but their ticket opens without a quantity.
    fn nothing_to_sell(&mut self, holding: &Holding, mtf: bool) -> bool {
        let pledged = if mtf { 0 } else { holding.collateral_quantity };
        if holding_sell_quantity(holding, mtf) != 0 || pledged != 0 {
            return false;
        }
        let kind = if mtf { "MTF shares" } else { "shares" };
        self.toast(
            ToastLevel::Info,
            format!(
                "you have no {kind} of {} left to sell",
                holding.tradingsymbol
            ),
        );
        true
    }

    pub(in crate::tui::app) fn key_holdings(&mut self, pane: PaneId, key: KeyEvent) {
        if key.code == KeyCode::Char('u') {
            self.set_holdings_mtf(!self.holdings_mtf);
            return;
        }
        if key.code == KeyCode::Char('a') {
            if self.trading_disabled() {
                return;
            }
            if !self.holdings_authorisation_available() {
                let message = if self.profile.is_some() {
                    "CDSL authorisation is not required for this account"
                } else if std::mem::take(&mut self.profile_failed) {
                    data::spawn_refresh_profile(self.client.clone(), self.events_tx.clone());
                    "account authorisation status did not load; asking Kite again"
                } else {
                    "account authorisation status is still loading"
                };
                self.toast(ToastLevel::Info, message);
                return;
            }
            self.modals
                .push(Modal::Confirm(Box::new(ConfirmState::plain(
                    "Authorise holdings with CDSL".to_string(),
                    vec![
                        ("Holdings".to_string(), "all demat holdings".to_string()),
                        (
                            "Next".to_string(),
                            "opens Kite Web for CDSL TPIN/OTP authorisation".to_string(),
                        ),
                        (
                            "Security".to_string(),
                            "TPIN and OTP are entered only in the external CDSL flow".to_string(),
                        ),
                    ],
                    PendingAction::AuthoriseHoldings,
                ))));
            return;
        }
        if !matches!(key.code, KeyCode::Char('b' | 's' | 'g' | 'B')) {
            return;
        }
        let Some(holding) = self.selected_holding_in(pane).cloned() else {
            return;
        };
        let free_quantity = data::holding_free_quantity(&holding);
        let mtf = self.holdings_mtf
            || free_quantity == 0 && holding.mtf.as_ref().is_some_and(|mtf| mtf.quantity > 0);
        let product = if mtf { "MTF" } else { "CNC" };
        let sell_quantity = holding_sell_quantity(&holding, mtf);
        let closing = holding_closing(&holding);
        if matches!(key.code, KeyCode::Char('s' | 'g')) && self.nothing_to_sell(&holding, mtf) {
            return;
        }
        match key.code {
            KeyCode::Char('b' | 's') => {
                let side = if key.code == KeyCode::Char('b') {
                    Side::Buy
                } else {
                    Side::Sell
                };
                let quantity = if side == Side::Sell { sell_quantity } else { 0 };
                self.open_ticket(
                    side,
                    holding.exchange,
                    holding.tradingsymbol,
                    holding.instrument_token,
                    quantity,
                    Some(product),
                );
                self.set_ticket_closing(closing, sell_quantity);
            }
            KeyCode::Char('g') => {
                self.open_gtt_ticket(
                    Side::Sell,
                    holding.exchange,
                    holding.tradingsymbol,
                    holding.instrument_token,
                    sell_quantity,
                    Some(product),
                    None,
                    None,
                    None,
                );
                self.set_ticket_closing(closing, sell_quantity);
            }

            KeyCode::Char('B') => self.open_alert_form(
                &holding.exchange,
                &holding.tradingsymbol,
                holding.instrument_token,
                "",
            ),
            _ => {}
        }
    }

    pub fn holdings_order_in(&self, pane: PaneId) -> Vec<usize> {
        let Some(instance) = self.holdings_pane_of(pane) else {
            return Vec::new();
        };
        let Some(holdings) = self.holdings.as_deref() else {
            return Vec::new();
        };
        let order = |sort| {
            if !self.holdings_mtf {
                return holdings_order(holdings, |token| self.live_ltp(token), sort);
            }
            let (natural, parts): (Vec<usize>, Vec<Holding>) = holdings
                .iter()
                .enumerate()
                .filter_map(|(row, holding)| Some((row, data::holding_mtf_part(holding)?)))
                .unzip();
            holdings_order(&parts, |token| self.live_ltp(token), sort)
                .into_iter()
                .map(|row| natural[row])
                .collect()
        };
        match instance.sort() {
            HoldingsSort::Symbol => instance.cached_order(self.holdings_gen, order),
            sort => order(sort),
        }
    }

    pub fn overview_holdings_display_order(&self) -> Vec<usize> {
        match &self.holdings {
            Some(holdings) => overview_holdings_order(holdings, |t| self.live_ltp(t)),
            None => Vec::new(),
        }
    }

    pub fn overview_holdings_row(&self, display: &[usize]) -> usize {
        let holdings = self.holdings.as_deref().unwrap_or_default();
        self.books
            .overview_holdings
            .display_row(display, |i| holdings.get(i).map(holding_key))
    }

    pub(in crate::tui::app) fn selected_holding_in(&self, pane: PaneId) -> Option<&Holding> {
        let instance = self.holdings_pane_of(pane)?;
        let order = self.holdings_order_in(pane);
        let holdings = self.holdings.as_deref().unwrap_or_default();
        instance
            .target(&order, |i| holdings.get(i).map(holding_key))
            .and_then(|natural| holdings.get(natural))
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::test_support::{
        H, W, char_key, holding, holdings_app, ltp_tick, master_inst, mock_app, press_at,
        region_of, render, test_app,
    };
    use super::super::super::{App, HoldingsSort, Modal, ui};
    use super::{holdings_order, overview_holdings_order};
    use crate::tui::data::DataEvent;
    use crate::tui::workspace::PaneId;
    use kiteconnect::ticker::TickerEvent;

    fn no_live(_token: u32) -> Option<f64> {
        None
    }

    #[test]
    fn holdings_sort_pnl_pct_descends() {
        let hs = [
            holding("AAA", 1, 100.0, 110.0, 100.0, 10),
            holding("BBB", 2, 100.0, 130.0, 100.0, 1),
            holding("CCC", 3, 100.0, 90.0, 100.0, 10),
        ];
        assert_eq!(
            holdings_order(&hs, no_live, HoldingsSort::ChgPct),
            vec![1, 0, 2]
        );
    }

    #[test]
    fn holdings_sort_pnl_abs_and_value_descend() {
        let hs = [
            holding("AAA", 1, 100.0, 110.0, 100.0, 10),
            holding("BBB", 2, 100.0, 130.0, 100.0, 1),
            holding("CCC", 3, 100.0, 90.0, 100.0, 10),
        ];
        assert_eq!(
            holdings_order(&hs, no_live, HoldingsSort::PnlAbs),
            vec![0, 1, 2]
        );
        assert_eq!(
            holdings_order(&hs, no_live, HoldingsSort::Value),
            vec![0, 2, 1]
        );
    }

    #[test]
    fn holdings_sort_symbol_ascends() {
        let hs = [
            holding("CCC", 1, 100.0, 90.0, 100.0, 10),
            holding("AAA", 2, 100.0, 110.0, 100.0, 10),
            holding("BBB", 3, 100.0, 130.0, 100.0, 10),
        ];
        assert_eq!(
            holdings_order(&hs, no_live, HoldingsSort::Symbol),
            vec![1, 2, 0]
        );
    }

    #[test]
    fn holdings_sort_is_stable_for_equal_keys() {
        let hs = [
            holding("AAA", 1, 100.0, 110.0, 100.0, 10),
            holding("BBB", 2, 100.0, 110.0, 100.0, 10),
            holding("CCC", 3, 100.0, 110.0, 100.0, 10),
        ];
        assert_eq!(
            holdings_order(&hs, no_live, HoldingsSort::ChgPct),
            vec![0, 1, 2]
        );
    }

    #[test]
    fn holdings_sort_sinks_undefined_metric() {
        let hs = [
            holding("AAA", 1, 0.0, 110.0, 100.0, 10),
            holding("BBB", 2, 100.0, 130.0, 100.0, 10),
        ];
        assert_eq!(
            holdings_order(&hs, no_live, HoldingsSort::ChgPct),
            vec![1, 0]
        );
    }

    #[test]
    fn a_holding_whose_pnl_is_not_shown_sorts_last() {
        let mut flagged = holding("FLAGGED", 1, 100.0, 200.0, 100.0, 10);
        flagged.discrepancy = true;
        let hs = [
            flagged,
            holding("UNPRICED", 2, 100.0, 0.0, 100.0, 10),
            holding("LOSS", 3, 100.0, 95.0, 100.0, 10),
            holding("GAIN", 4, 100.0, 105.0, 100.0, 10),
        ];
        for mode in [HoldingsSort::ChgPct, HoldingsSort::PnlAbs] {
            assert_eq!(
                holdings_order(&hs, no_live, mode),
                vec![3, 2, 0, 1],
                "{mode:?}"
            );
        }
        assert_eq!(
            holdings_order(&hs, no_live, HoldingsSort::Value),
            vec![0, 3, 2, 1],
            "the table still shows a flagged holding's value"
        );
    }

    #[test]
    fn a_holding_without_quantity_has_a_pnl_but_no_chg_pct() {
        let hs = [
            holding("EMPTY", 1, 100.0, 200.0, 100.0, 0),
            holding("LOSS", 2, 100.0, 95.0, 100.0, 10),
        ];
        assert_eq!(
            holdings_order(&hs, no_live, HoldingsSort::ChgPct),
            vec![1, 0]
        );
        assert_eq!(
            holdings_order(&hs, no_live, HoldingsSort::PnlAbs),
            vec![0, 1]
        );
    }

    #[test]
    fn holdings_sort_uses_live_price_over_last() {
        let hs = [
            holding("AAA", 1, 100.0, 110.0, 100.0, 10),
            holding("BBB", 2, 100.0, 105.0, 100.0, 10),
        ];

        let live = |token: u32| (token == 2).then_some(200.0);
        assert_eq!(holdings_order(&hs, live, HoldingsSort::ChgPct), vec![1, 0]);
    }

    #[test]
    fn holdings_authorisation_is_only_offered_to_consent_accounts() {
        let mut app = test_app();
        app.set_pane(PaneId::PortfolioHoldings);
        app.profile = Some({
            let mut row = crate::tui::data::test_models::profile();
            row.meta = {
                let mut row = crate::tui::data::test_models::profile_meta();
                row.poa = Some("ddpi".to_string());
                row
            };
            row
        });
        app.on_key(char_key('a'));
        assert!(app.modals.is_empty());

        app.profile = Some({
            let mut row = crate::tui::data::test_models::profile();
            row.meta = {
                let mut row = crate::tui::data::test_models::profile_meta();
                row.poa = Some("consent".to_string());
                row
            };
            row
        });
        app.on_key(char_key('a'));
        assert!(matches!(app.modals.last(), Some(Modal::Confirm(_))));
    }

    #[tokio::test]
    async fn the_authorise_key_asks_again_for_a_profile_that_failed_to_load() {
        let server = httpmock::MockServer::start_async().await;
        let full_profile = server
            .mock_async(|when, then| {
                when.method(httpmock::Method::GET)
                    .path("/user/profile/full");
                then.status(200)
                    .body(include_str!("../../../../mock_responses/full_profile.json"));
            })
            .await;
        let (mut app, mut events) = mock_app(&server);
        app.set_pane(PaneId::PortfolioHoldings);
        let toast = |app: &App| app.visible_toast().expect("a message").text.clone();

        app.on_key(char_key('a'));
        assert_eq!(
            toast(&app),
            "account authorisation status is still loading",
            "the read made at start is not back yet"
        );

        app.on_data(DataEvent::Profile(Err("lost connection to Kite".into())));
        app.on_key(char_key('a'));
        assert_eq!(
            toast(&app),
            "account authorisation status did not load; asking Kite again"
        );
        app.on_key(char_key('a'));
        assert_eq!(toast(&app), "account authorisation status is still loading");

        let event = tokio::time::timeout(std::time::Duration::from_secs(5), events.recv())
            .await
            .expect("the profile is read again")
            .expect("the channel stays open");
        app.on_event(event);
        assert!(app.profile.is_some());
        full_profile.assert_calls_async(1).await;
    }

    #[test]
    fn overview_holdings_order_includes_pledged_and_ranks_by_total_value() {
        let mut fully_pledged = holding("PLEDGED", 1, 100.0, 100.0, 100.0, 0);
        fully_pledged.collateral_quantity = 50;
        let mixed = {
            let mut h = holding("MIXED", 2, 100.0, 100.0, 100.0, 5);
            h.collateral_quantity = 20;
            h
        };
        let free = holding("FREE", 3, 100.0, 200.0, 100.0, 10);
        let holdings = [fully_pledged, mixed, free];

        let order = overview_holdings_order(&holdings, |_| None);

        assert_eq!(order, vec![0, 1, 2]);
    }

    fn mtf(quantity: i64) -> kiteconnect::MtfHolding {
        let mut mtf = crate::tui::data::test_models::mtf();
        mtf.quantity = quantity;
        mtf.average_price = 100.0;
        mtf
    }

    #[test]
    fn the_mtf_filter_trades_the_mtf_shares_of_the_listed_row() {
        let mut app = holdings_app();
        app.instruments = Some(std::sync::Arc::new(
            crate::tui::instruments::InstrumentStore::new(
                (0u32..5)
                    .map(|i| master_inst("NSE", "NSE", &format!("H{i}"), 100 + i))
                    .collect(),
            ),
        ));
        let holdings = app.holdings.as_mut().unwrap();
        holdings[1].mtf = Some(mtf(3));
        holdings[3].mtf = Some(mtf(7));
        app.set_selection(0);

        app.on_key(char_key('u'));
        assert_eq!(app.holdings_order_in(PaneId::PortfolioHoldings), vec![3, 1]);
        let sells = |app: &mut super::App| {
            app.on_key(char_key('s'));
            let Some(Modal::Ticket(ticket)) = app.modals.pop() else {
                panic!("expected a ticket");
            };
            (
                ticket.tradingsymbol.clone(),
                ticket.qty.clone(),
                crate::tui::app::PRODUCTS[ticket.product],
            )
        };
        assert_eq!(sells(&mut app), ("H3".into(), "7".into(), "MTF"));

        app.on_key(char_key('u'));
        assert_eq!(app.holdings_order_in(PaneId::PortfolioHoldings).len(), 5);
        assert_eq!(sells(&mut app), ("H3".into(), "1".into(), "CNC"));
    }

    #[test]
    fn a_holding_with_nothing_to_sell_never_suggests_a_quantity() {
        let sell = |key: char, mtf_only: bool, free: i64, pledged: i64, left: i64| {
            let mut app = test_app();
            app.list_contracts_for_test(&[("NSE", "INFY", 1)]);
            let mut row = holding("INFY", 1, 100.0, 110.0, 100.0, free);
            row.collateral_quantity = pledged;
            let mut part = mtf(left);
            part.used_quantity = 5;
            row.mtf = Some(part);
            app.holdings = Some(vec![row]);
            app.set_pane(PaneId::PortfolioHoldings);
            app.set_holdings_mtf(mtf_only);
            app.on_key(char_key(key));
            match app.modals.pop() {
                Some(Modal::Ticket(ticket)) => Ok(ticket.qty.to_string()),
                None => Err(app.visible_toast().expect("a reason").text.clone()),
                other => panic!("unexpected {other:?}"),
            }
        };
        for key in ['s', 'g'] {
            assert_eq!(
                sell(key, true, 12, 0, 0),
                Err("you have no MTF shares of INFY left to sell".to_string()),
                "{key}: the ordinary shares are another product"
            );
            assert_eq!(
                sell(key, false, 0, 0, 0),
                Err("you have no shares of INFY left to sell".to_string()),
                "{key}"
            );
            assert_eq!(sell(key, true, 12, 0, 3), Ok("3".to_string()), "{key}");
            assert_eq!(sell(key, false, 12, 0, 0), Ok("12".to_string()), "{key}");
            assert_eq!(
                sell(key, false, 0, 50, 0),
                Ok(String::new()),
                "{key}: pledged shares wait for a quantity"
            );
        }
        assert_eq!(sell('b', true, 12, 0, 0), Ok("1".to_string()), "a buy");
    }

    #[test]
    fn bse_gtt_from_filtered_holdings_uses_the_mtf_quantity_and_product() {
        let mut app = holdings_app();
        let row = &mut app.holdings.as_mut().unwrap()[0];
        row.exchange = "BSE".into();
        row.mtf = Some(mtf(50));
        app.instruments = Some(std::sync::Arc::new(
            crate::tui::instruments::InstrumentStore::new(vec![master_inst(
                "BSE", "BSE", "H0", 100,
            )]),
        ));

        app.on_key(char_key('u'));
        app.on_key(char_key('g'));
        let Some(Modal::Ticket(ticket)) = app.modals.last() else {
            panic!("expected a GTT ticket");
        };
        assert_eq!(ticket.qty, "50");
        assert_eq!(crate::tui::app::PRODUCTS[ticket.product], "MTF");
    }

    #[tokio::test]
    async fn opening_a_holding_from_overview_clears_the_mtf_filter() {
        let mut app = holdings_app();
        app.holdings.as_mut().unwrap()[1].mtf = Some(mtf(3));
        app.on_key(char_key('u'));
        app.show_pane(PaneId::OverviewHoldings);
        app.set_selection(1);
        app.enter_focused_pane();
        let opened = app.selected_holding_in(PaneId::PortfolioHoldings).unwrap();
        assert_eq!(opened.tradingsymbol, "H4");
    }

    #[test]
    fn the_sort_key_still_cycles_every_mode_in_order() {
        let mut app = holdings_app();
        for expected in [
            HoldingsSort::PnlAbs,
            HoldingsSort::Value,
            HoldingsSort::DayPct,
            HoldingsSort::Symbol,
            HoldingsSort::ChgPct,
        ] {
            app.on_key(char_key('S'));
            assert_eq!(app.books.portfolio_holdings.sort(), expected);
        }
    }

    #[test]
    fn a_row_click_queued_behind_a_reranking_tick_selects_nothing() {
        let mut app = test_app();
        app.set_pane(PaneId::PortfolioHoldings);
        app.holdings = Some(vec![
            holding("FIRST", 100, 100.0, 120.0, 100.0, 1),
            holding("SECOND", 101, 100.0, 110.0, 100.0, 1),
        ]);
        app.set_selection(0);
        render(&app, W, H);
        let rows = region_of(&app, |action| {
            matches!(
                action,
                ui::HitAction::Rows {
                    list: ui::HitList::Pane(PaneId::PortfolioHoldings),
                    ..
                }
            )
        });
        assert_eq!(app.holdings_order_in(PaneId::PortfolioHoldings), vec![0, 1]);

        app.on_ws(TickerEvent::Ticks(vec![ltp_tick(101, 150.0)]));
        assert_eq!(app.holdings_order_in(PaneId::PortfolioHoldings), vec![1, 0]);
        press_at(&mut app, rows.rect.x + 2, rows.rect.y);
        let selected = app
            .selected_holding_in(PaneId::PortfolioHoldings)
            .expect("a holding stays selected");
        assert_eq!(
            selected.tradingsymbol, "FIRST",
            "the stale row target selected the holding the tick moved up"
        );
    }

    #[test]
    fn a_row_click_queued_behind_a_repricing_tick_still_selects() {
        let mut app = test_app();
        app.set_pane(PaneId::PortfolioHoldings);
        app.holdings = Some(vec![
            holding("FIRST", 100, 100.0, 120.0, 100.0, 1),
            holding("SECOND", 101, 100.0, 110.0, 100.0, 1),
        ]);
        app.set_selection(0);
        render(&app, W, H);
        let rows = region_of(&app, |action| {
            matches!(
                action,
                ui::HitAction::Rows {
                    list: ui::HitList::Pane(PaneId::PortfolioHoldings),
                    ..
                }
            )
        });

        app.on_ws(TickerEvent::Ticks(vec![ltp_tick(101, 115.0)]));
        assert_eq!(app.holdings_order_in(PaneId::PortfolioHoldings), vec![0, 1]);
        press_at(&mut app, rows.rect.x + 2, rows.rect.y + 1);
        let selected = app
            .selected_holding_in(PaneId::PortfolioHoldings)
            .expect("a holding is selected");
        assert_eq!(selected.tradingsymbol, "SECOND");
    }
}
