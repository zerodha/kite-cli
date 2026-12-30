//! Privacy mode: the panes mask what you own and trade. Tickets and reviews
//! don't, because you check them before you send.

use super::{App, ToastLevel};
use crate::tui::settings;

impl App {
    pub(super) fn toggle_privacy(&mut self) {
        self.privacy = !self.privacy;
        // Saved, so that a restart while you share the screen shows nothing.
        if let Some(path) = self.settings_file()
            && let Err(err) = settings::save_privacy(&path, self.privacy)
        {
            self.toast(
                ToastLevel::Error,
                format!("privacy mode applied but not saved: {err}"),
            );
            return;
        }
        self.toast(
            ToastLevel::Info,
            if self.privacy {
                "account figures hidden, H shows them"
            } else {
                "account figures shown"
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{
        ato_alert, char_key, holding, position, render, sample_order, test_app,
    };
    use super::super::{App, Modal, OrderDetailState, ui};
    use super::settings;
    use crate::instruments::{OptionLeg, OptionRow};
    use crate::tui::bids::{Application, BidOrder, Instrument, Section};
    use crate::tui::data::{OrderHistoryRequest, test_models};
    use crate::tui::instruments::OptionChain;
    use crate::tui::workspace::{PaneId, Preset};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;

    /// The same symbols and prices for every account. Only what they own and
    /// trade differs, and whether it gains.
    fn account(quantity: i64, average: f64, money: f64) -> App {
        #[expect(clippy::cast_precision_loss, reason = "small test quantities")]
        let units = quantity as f64;
        let mut app = test_app();

        let mut row = position("AAA", 101, quantity, money, 100.0, 90.0);
        row.average_price = average;
        row.realised = money;
        let mut positions = test_models::positions();
        positions.net = vec![row];
        app.positions = Some(positions);
        // The position is in the call of the only strike.
        app.set_chain_for_test(OptionChain {
            underlying: "AAA".into(),
            exchange: "NFO".into(),
            expiries: vec!["2026-12-29".into()],
            expiry: Some("2026-12-29".into()),
            rows: vec![OptionRow {
                strike: 100.0,
                call: Some(OptionLeg {
                    instrument_token: 101,
                    tradingsymbol: "AAA".into(),
                    exchange: "NFO".into(),
                    lot_size: 1,
                    tick_size: 0.05,
                }),
                put: None,
            }],
        });
        app.holdings = Some(vec![holding("BBB", 102, average, 100.0, 90.0, quantity)]);
        let mut fund = test_models::mf();
        fund.tradingsymbol = "FUND".into();
        fund.quantity = units;
        fund.average_price = average;
        fund.last_price = 100.0;
        fund.close_price = Some(90.0);
        app.mf_holdings = Some(vec![fund]);
        let mut auction = test_models::auction();
        auction.quantity = quantity;
        auction.average_price = average;
        auction.last_price = 100.0;
        app.auctions = Some(vec![auction]);

        let mut order = sample_order("OPEN");
        order.quantity = units;
        order.pending_quantity = units;
        app.orders = Some(vec![order]);
        let mut gtt = test_models::gtt();
        for order in &mut gtt.orders {
            order.quantity = units;
        }
        app.gtts = Some(vec![gtt]);
        let mut alert = ato_alert();
        alert.basket.as_mut().unwrap().items[0].params["quantity"] = quantity.into();
        app.set_alerts(vec![alert]);

        app.bids.ipo = Some(Vec::new());
        app.bids.applications = Some(vec![Application {
            symbol: "NEWIPO".into(),
            status: "allotted".into(),
            allotment_quantity: quantity,
            ..Application::default()
        }]);
        app.bids.government = Some(vec![Instrument {
            symbol: "657GS2033".into(),
            order: Some(BidOrder {
                status: "PLACED".into(),
                price: 100.0,
                quantity,
            }),
            ..Instrument::default()
        }]);

        app.margin_available = Some(money);
        let mut funds = test_models::funds();
        for segment in [&mut funds.equity].into_iter().chain(&mut funds.commodity) {
            segment.net = money;
            segment.available.cash = money;
            segment.available.live_balance = Some(money);
            segment.utilised.debits = money;
        }
        app.funds = Some(funds);
        app
    }

    /// What is drawn below the header, whose clock moves.
    fn drawn(app: &App, width: u16) -> Buffer {
        let mut terminal = Terminal::new(TestBackend::new(width, 40)).unwrap();
        terminal.draw(|frame| ui::draw(frame, app)).unwrap();
        let mut buffer = terminal.backend().buffer().clone();
        for x in 0..width {
            buffer[(x, 0)].reset();
        }
        buffer
    }

    fn two_accounts(open: impl Fn(&mut App)) -> [App; 2] {
        let mut accounts = [
            account(12, 80.0, 1_234.0),
            account(-9_876_543, 120.0, -87_654_321.0),
        ];
        accounts.iter_mut().for_each(open);
        accounts
    }

    /// Whether the two accounts look the same on what `open` opens, in a narrow
    /// and a wide terminal.
    fn same(privacy: bool, open: impl Fn(&mut App)) -> bool {
        let mut accounts = two_accounts(open);
        for app in &mut accounts {
            app.privacy = privacy;
        }
        let [one, other] = accounts;
        [80, 200]
            .into_iter()
            .all(|width| drawn(&one, width) == drawn(&other, width))
    }

    fn assert_masked(screen: &str, open: impl Fn(&mut App)) {
        assert!(!same(false, &open), "{screen} has no figures to mask");
        assert!(same(true, &open), "{screen} tells the two accounts apart");
    }

    #[test]
    fn privacy_mode_draws_every_account_the_same() {
        let _guard = settings::theme_guard(settings::Theme::DEFAULT);
        let mut with_figures = Vec::new();
        for pane in Preset::ALL.into_iter().flat_map(Preset::panes).copied() {
            let open = |app: &mut App| app.set_pane(pane);
            assert!(same(true, open), "{pane:?} tells the two accounts apart");
            if !same(false, open) {
                with_figures.push(pane);
            }
        }
        assert_eq!(
            with_figures,
            [
                PaneId::OverviewPositions,
                PaneId::OverviewHoldings,
                PaneId::TradingOrders,
                PaneId::PortfolioPositions,
                PaneId::PortfolioMf,
                PaneId::PortfolioHoldings,
                PaneId::PortfolioFunds,
                PaneId::DerivativesChain,
                PaneId::OrdersBook,
                PaneId::OrdersGtt,
                PaneId::OrdersAlerts,
                PaneId::InvestBids
            ]
        );
        assert_masked("Overview", |app| app.set_workspace(Preset::Overview));
        assert_masked("Position groups", |app| {
            app.set_pane(PaneId::PortfolioPositions);
            app.list_contracts_for_test(&[("NSE", "AAA", 101)]);
            app.on_key(char_key('u'));
            app.on_key(char_key('U'));
        });
        for section in [Section::Government, Section::Ipo, Section::Auctions] {
            assert_masked(section.title(), |app| {
                app.set_pane(PaneId::InvestBids);
                app.bids_pane.set_section(section);
            });
        }
        assert_masked("Funds", |app| {
            app.modals
                .push(Modal::Funds(crate::tui::form::FormViewport::default()));
        });
        assert_masked("Order", |app| {
            let order = app.orders.as_ref().unwrap()[0].clone();
            app.modals
                .push(Modal::OrderDetail(Box::new(OrderDetailState {
                    request: OrderHistoryRequest {
                        order_id: order.order_id.clone(),
                        seq: 1,
                    },
                    history: Some(Ok(vec![order.clone()])),
                    viewport: crate::tui::form::FormViewport::default(),
                    order,
                })));
        });
    }

    #[test]
    fn h_hides_the_figures_and_the_choice_is_saved() {
        let mut app = account(12, 80.0, 1_234.0);
        let path = std::env::temp_dir().join(format!("kite-privacy-{}.json", std::process::id()));
        app.settings_path = Some(path.clone());
        let saved = || settings::from_json(&std::fs::read_to_string(&path).unwrap());

        app.on_key(char_key('H'));
        assert_eq!(saved().privacy, Some(true));
        let header = |app: &App| super::super::test_support::screen(app, 200, 30);
        let hidden = header(&app);
        assert!(hidden.contains("privacy on"), "{hidden}");
        assert!(!hidden.contains("available |"), "{hidden}");

        app.on_key(char_key('F'));
        app.on_key(char_key('H'));
        assert!(matches!(app.modals.last(), Some(Modal::Funds(_))));
        assert!(header(&app).contains("₹1,234"));
        assert_eq!(saved().privacy, Some(false));
        render(&app, 80, 24);
        std::fs::remove_file(path).unwrap();
    }
}
