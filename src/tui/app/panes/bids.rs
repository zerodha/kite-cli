use super::super::App;
use crate::tui::bids::{self, Section as BidsSection};
use crate::tui::data;
use crate::tui::pane_state;
use crate::tui::workspace::PaneId;
use crossterm::event::{KeyCode, KeyEvent};

impl App {
    pub(in crate::tui::app) fn set_bids_section(&mut self, section: BidsSection) {
        if self.bids_pane.set_section(section) {
            self.refresh_bids();
        }
    }

    pub(in crate::tui::app) fn key_bids(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Char('a') && self.bids_pane.section() == BidsSection::Ipo {
            self.bids_pane.toggle_application_focus();
        } else if key.code == KeyCode::Enter {
            self.open_bids_web();
        } else if key.code == KeyCode::Char('s')
            && self.bids_pane.section() == BidsSection::Auctions
        {
            let row = self.bids_pane.target(&self.bids_row_keys());
            let Some(auction) = row
                .and_then(|row| {
                    self.auctions
                        .as_ref()
                        .and_then(|auctions| auctions.get(row))
                })
                .cloned()
            else {
                return;
            };
            self.open_auction_ticket(auction);
        }
    }

    fn bids_url(&self) -> &str {
        let section = self.bids_pane.section();
        if section == BidsSection::Ipo
            && !self.bids_pane.application_focus()
            && let Some(index) = self.bids_pane.target(&self.bids_row_keys())
            && let Some(row) = self.bids.ipo.as_ref().and_then(|rows| rows.get(index))
            && row.is_upcoming()
            && let Some(url) = row.ipo_url.as_deref()
        {
            return url;
        }
        section.web_url()
    }

    fn open_bids_web(&mut self) {
        data::spawn_external_link(self.events_tx.clone(), self.bids_url().to_owned());
    }

    /// Asks Kite for the open section if the workspace has the Bids pane.
    pub fn load_shown_bids(&self) {
        if self.pane_on_screen(PaneId::InvestBids) {
            self.refresh_bids();
        }
    }

    /// Asks Kite for the open section. Auctions have their own poller.
    pub(in crate::tui::app) fn refresh_bids(&self) {
        let section = self.bids_pane.section();
        if section == BidsSection::Auctions {
            return;
        }
        std::mem::drop(bids::spawn_refresh_instruments(
            self.client.clone(),
            self.events_tx.clone(),
            section,
        ));
        if section == BidsSection::Ipo {
            std::mem::drop(bids::spawn_refresh_applications(
                self.client.clone(),
                self.events_tx.clone(),
            ));
        }
    }

    pub(in crate::tui::app) fn bids_row_keys(&self) -> Vec<Option<pane_state::BidsRowId>> {
        use pane_state::BidsRowId;
        let named = |id: BidsRowId, key: &str| (!key.is_empty()).then_some(id);
        match self.bids_pane.section() {
            BidsSection::Auctions => self
                .auctions
                .as_deref()
                .unwrap_or_default()
                .iter()
                .map(|auction| {
                    named(
                        BidsRowId::Auction {
                            exchange: auction.exchange.clone(),
                            number: auction.auction_number.clone(),
                        },
                        &auction.auction_number,
                    )
                })
                .collect(),
            BidsSection::Ipo if self.bids_pane.application_focus() => self
                .bids
                .applications
                .as_deref()
                .unwrap_or_default()
                .iter()
                .map(|application| {
                    named(
                        BidsRowId::Application {
                            symbol: application.symbol.clone(),
                            investor_type: application.investor_type.clone(),
                            created_at: application.created_at.clone(),
                        },
                        &application.symbol,
                    )
                })
                .collect(),
            section => self
                .bids
                .instruments(section)
                .unwrap_or_default()
                .iter()
                .map(|instrument| {
                    named(
                        BidsRowId::Instrument {
                            label: instrument.label().to_string(),
                            kind: instrument.kind.clone(),
                        },
                        instrument.label(),
                    )
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::test_support::{
        H, W, char_key, holding, mock_app, press_at, region_of, render, test_app,
    };
    use super::super::super::ui;
    use crate::tui::bids::{self, Section as BidsSection};
    use crate::tui::data::{self, DataEvent};
    use crate::tui::event::AppEvent;
    use crate::tui::workspace::{Custom, PaneId, Preset, Slot, Tree, WorkspaceId};
    use httpmock::prelude::*;
    use std::time::Duration;
    use tokio::sync::mpsc;

    /// One mock per request the Bids pane can send, in the order `sent` counts them.
    fn bids_server(server: &MockServer) -> [httpmock::Mock<'_>; 6] {
        [
            ("/bids/ipo/instruments", Some("ipo")),
            ("/api/widgets/ipo", None),
            ("/ipo/applications", None),
            ("/bids/gsecs/instruments", None),
            ("/bids/corp_actions/instruments", None),
            ("/bids/ipo/instruments", Some("sse")),
        ]
        .map(|(path, kind)| {
            server.mock(|when, then| {
                let when = when.method(GET).path(path);
                if let Some(kind) = kind {
                    when.query_param("type", kind);
                }
                then.status(200)
                    .header("content-type", "application/json")
                    .body(r#"{"status":"success","data":[]}"#);
            })
        })
    }

    /// How often each mock was called, once no task can still send a request.
    async fn sent(
        app: &mut super::App,
        events: &mut mpsc::Receiver<AppEvent>,
        mocks: &[httpmock::Mock<'_>; 6],
    ) -> [usize; 6] {
        tokio::time::timeout(Duration::from_secs(10), async {
            while app.events_tx.strong_count() > 1 {
                while let Ok(event) = events.try_recv() {
                    app.on_event(event);
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("every request is answered");
        while let Ok(event) = events.try_recv() {
            app.on_event(event);
        }
        std::array::from_fn(|index| mocks[index].calls())
    }

    #[test]
    fn rows_that_share_a_symbol_or_a_number_can_each_be_selected() {
        let mut app = test_app();
        app.set_pane(PaneId::InvestBids);
        let mut stuck = Vec::new();
        let mut select_the_second = |app: &mut super::App, what: &'static str| {
            app.set_selection(0);
            app.on_key(char_key('j'));
            if app.pane_row(PaneId::InvestBids) != 1 {
                stuck.push(what);
            }
        };

        app.bids.corporate_actions = Some(
            ["buyback", "ofs"]
                .map(|kind| bids::Instrument {
                    symbol: "ACME".into(),
                    kind: kind.into(),
                    ..Default::default()
                })
                .to_vec(),
        );
        app.bids_pane.set_section(BidsSection::CorporateActions);
        select_the_second(&mut app, "corporate actions");

        let nse = data::test_models::auction();
        let mut bse = nse.clone();
        bse.exchange = "BSE".into();
        app.auctions = Some(vec![nse, bse]);
        app.bids_pane.set_section(BidsSection::Auctions);
        select_the_second(&mut app, "auctions");

        app.bids.applications = Some(
            ["IND", "SHA"]
                .map(|investor_type| bids::Application {
                    symbol: "ACME".into(),
                    investor_type: investor_type.into(),
                    created_at: "2026-09-10 10:00:00".into(),
                    ..Default::default()
                })
                .to_vec(),
        );
        app.bids_pane.set_section(BidsSection::Ipo);
        app.bids_pane.focus_applications();
        select_the_second(&mut app, "applications");
        assert_eq!(stuck, Vec::<&str>::new());
    }

    #[tokio::test]
    async fn a_session_loads_bids_at_start_only_when_they_are_on_screen() {
        let mine = WorkspaceId::Custom(Slot::ALL[0]);
        for (workspace, expected) in [
            (Preset::Overview.into(), [0; 6]),
            (Preset::Trading.into(), [0; 6]),
            (Preset::Invest.into(), [1, 1, 1, 0, 0, 0]),
            (mine, [1, 1, 1, 0, 0, 0]),
        ] {
            let server = MockServer::start();
            let mocks = bids_server(&server);
            let (mut app, mut events) = mock_app(&server);
            app.workspaces.set_custom(
                Slot::ALL[0],
                Custom::new("Mine".into(), Tree::Pane(PaneId::InvestBids)),
            );
            app.set_workspace(workspace);
            app.load_shown_bids();
            assert_eq!(
                sent(&mut app, &mut events, &mocks).await,
                expected,
                "{workspace:?}"
            );
        }
    }

    #[tokio::test]
    async fn the_bids_pane_asks_only_for_the_section_it_shows() {
        let server = MockServer::start();
        let mocks = bids_server(&server);
        let (mut app, mut events) = mock_app(&server);

        app.on_key(char_key('6'));
        let ipo = [1, 1, 1, 0, 0, 0];
        assert_eq!(sent(&mut app, &mut events, &mocks).await, ipo);
        assert!(app.bids.ipo.is_some() && app.bids.applications.is_some());

        for (section, expected) in [
            (BidsSection::Government, [1, 1, 1, 1, 0, 0]),
            // Auctions have their own poller.
            (BidsSection::Auctions, [1, 1, 1, 1, 0, 0]),
            (BidsSection::CorporateActions, [1, 1, 1, 1, 1, 0]),
            (BidsSection::Sse, [1, 1, 1, 1, 1, 1]),
            (BidsSection::Ipo, [2, 2, 2, 1, 1, 1]),
        ] {
            app.on_key(char_key(']'));
            assert_eq!(app.bids_pane.section(), section);
            assert_eq!(
                sent(&mut app, &mut events, &mocks).await,
                expected,
                "{section:?}"
            );
        }

        app.set_bids_section(BidsSection::Ipo);
        assert_eq!(
            sent(&mut app, &mut events, &mocks).await,
            [2, 2, 2, 1, 1, 1],
            "a click on the section already shown changes nothing"
        );

        app.set_bids_section(BidsSection::Government);
        assert!(
            app.bids.government.is_some(),
            "the old rows stay on screen while the new ones load"
        );
        assert_eq!(
            sent(&mut app, &mut events, &mocks).await,
            [2, 2, 2, 2, 1, 1]
        );
        app.on_key(char_key('1'));
        app.on_key(char_key('6'));
        assert_eq!(
            sent(&mut app, &mut events, &mocks).await,
            [2, 2, 2, 3, 1, 1],
            "each visit reads the section again"
        );
    }

    fn first_row(app: &super::App, applications: bool) -> ratatui::layout::Rect {
        region_of(app, |action| match action {
            ui::HitAction::Rows { list, .. } => {
                matches!(list, ui::HitList::BidsApplications(_)) == applications
            }
            _ => false,
        })
        .rect
    }

    #[test]
    fn a_bids_refresh_that_replaces_a_drawn_record_retires_its_row_target() {
        let issue = |symbol: &str| bids::Instrument {
            symbol: symbol.into(),
            ..Default::default()
        };
        for section in [
            BidsSection::Ipo,
            BidsSection::Government,
            BidsSection::CorporateActions,
            BidsSection::Sse,
        ] {
            let mut app = test_app();
            app.set_pane(PaneId::InvestBids);
            app.bids_pane.set_section(section);
            app.bids
                .set_instruments(section, Ok(vec![issue("AAA"), issue("ZZZ")]));
            app.set_selection(1);
            render(&app, W, H);
            let row = first_row(&app, false);

            app.on_data(DataEvent::Bids(bids::Event::Instruments {
                section,
                result: Ok(vec![issue("BBB"), issue("ZZZ")]),
            }));
            let selected = app.pane_row(PaneId::InvestBids);
            press_at(&mut app, row.x + 2, row.y);
            assert_eq!(
                app.pane_row(PaneId::InvestBids),
                selected,
                "{section:?}: the click was aimed at AAA, which is gone"
            );
        }

        let application = |symbol: &str| bids::Application {
            symbol: symbol.into(),
            created_at: "2026-09-01".into(),
            ..Default::default()
        };
        let mut app = test_app();
        app.set_pane(PaneId::InvestBids);
        app.bids_pane.focus_applications();
        app.bids
            .set_applications(Ok(vec![application("AAA"), application("ZZZ")]));
        app.set_selection(1);
        render(&app, W, H);
        let row = first_row(&app, true);

        app.on_data(DataEvent::Bids(bids::Event::Applications(Ok(vec![
            application("BBB"),
            application("ZZZ"),
        ]))));
        let selected = app.pane_row(PaneId::InvestBids);
        press_at(&mut app, row.x + 2, row.y);
        assert_eq!(
            app.pane_row(PaneId::InvestBids),
            selected,
            "the click was aimed at the AAA application, which is gone"
        );

        render(&app, W, H);
        let mut updated = vec![application("BBB"), application("ZZZ")];
        updated[0].status = "failed".into();
        app.on_data(DataEvent::Bids(bids::Event::Applications(Ok(updated))));
        press_at(&mut app, row.x + 2, row.y);
        assert_eq!(app.pane_row(PaneId::InvestBids), 0);
    }

    #[test]
    fn an_auctions_refresh_that_replaces_a_drawn_record_retires_its_row_target() {
        let auction = |symbol: &str, number: &str| {
            let mut row = crate::tui::data::test_models::auction();
            let holding = holding(symbol, 1, 100.0, 110.0, 100.0, 1);
            row.tradingsymbol = holding.tradingsymbol;
            row.exchange = holding.exchange;
            row.instrument_token = holding.instrument_token;
            row.quantity = holding.quantity;
            row.t1_quantity = holding.t1_quantity;
            row.collateral_quantity = holding.collateral_quantity;
            row.average_price = holding.average_price;
            row.last_price = holding.last_price;
            row.close_price = holding.close_price;
            row.discrepancy = holding.discrepancy;
            row.auction_number = number.into();
            row
        };
        let mut app = test_app();
        app.set_pane(PaneId::InvestBids);
        app.set_bids_section(BidsSection::Auctions);
        app.on_data(DataEvent::Auctions(Ok(vec![
            auction("AAA", "AUC-1"),
            auction("ZZZ", "AUC-9"),
        ])));
        app.set_selection(1);
        render(&app, W, H);
        let row = first_row(&app, false);

        app.on_data(DataEvent::Auctions(Ok(vec![
            auction("BBB", "AUC-2"),
            auction("ZZZ", "AUC-9"),
        ])));
        let selected = app.pane_row(PaneId::InvestBids);
        press_at(&mut app, row.x + 2, row.y);
        assert_eq!(
            app.pane_row(PaneId::InvestBids),
            selected,
            "the click was aimed at AUC-1, which is gone"
        );

        render(&app, W, H);
        let mut repriced = vec![auction("BBB", "AUC-2"), auction("ZZZ", "AUC-9")];
        repriced[0].last_price = 120.0;
        app.on_data(DataEvent::Auctions(Ok(repriced)));
        press_at(&mut app, row.x + 2, row.y);
        assert_eq!(app.pane_row(PaneId::InvestBids), 0);
    }

    #[test]
    fn only_upcoming_issues_open_calendar_details() {
        let mut app = test_app();
        app.set_pane(PaneId::InvestBids);
        let details = "https://zerodha.com/ipo/42/next-ltd";
        let issue = |symbol: &str, status: &str, url: Option<&str>| bids::Instrument {
            symbol: symbol.into(),
            status: status.into(),
            ipo_url: url.map(str::to_owned),
            ..Default::default()
        };
        app.bids.ipo = Some(vec![
            issue("OPEN", "preapply", Some(details)),
            issue("NEXT", "upcoming", Some(details)),
            issue("LATER", "upcoming", None),
        ]);
        let kite = BidsSection::Ipo.web_url();
        app.set_selection(0);
        assert_eq!(app.bids_url(), kite);
        app.set_selection(2);
        assert_eq!(app.bids_url(), kite);
        app.set_selection(1);
        assert_eq!(app.bids_url(), details);
        app.bids_pane.focus_applications();
        assert_eq!(app.bids_url(), kite);
        app.bids_pane.set_section(BidsSection::Government);
        assert_eq!(app.bids_url(), BidsSection::Government.web_url());
    }

    #[test]
    fn bids_external_link_completion_keeps_success_and_failure_actionable() {
        let mut app = test_app();
        let url = "https://kite.zerodha.com/bids/ipo";
        app.on_data(DataEvent::ExternalLink(Ok(url.into())));
        assert!(app.toasts().back().is_some_and(|toast| {
            toast
                .text
                .contains("browser launch started: https://kite.zerodha.com/bids/ipo")
        }));

        app.on_data(DataEvent::ExternalLink(Err(format!(
            "could not start xdg-open. Open this URL manually: {url}"
        ))));
        assert!(
            app.toasts()
                .back()
                .is_some_and(|toast| toast.text.contains("Open this URL manually"))
        );
    }
}
