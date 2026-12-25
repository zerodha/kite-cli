mod results;
mod websocket;

use super::charts::now_epoch;
use super::notifications::ToastSource;
use super::{App, Book, Modal, ToastLevel};
use crate::instruments::last_publication_cutoff;
use crate::tui::bids;
use crate::tui::candles::SeriesKey;
use crate::tui::data::{self, DataEvent, OrderReply};
use crate::tui::event::AppEvent;
use crate::tui::workspace::PaneId;
use crossterm::event::{MouseEvent, MouseEventKind};

impl App {
    pub fn on_event(&mut self, event: AppEvent) {
        self.toast_source = match &event {
            AppEvent::Data(event) if event.is_write_result() => {
                self.writes_in_flight = self.writes_in_flight.saturating_sub(1);
                ToastSource::WriteResult
            }
            AppEvent::Data(_) | AppEvent::Ws(_) | AppEvent::Timer | AppEvent::Session(_) => {
                ToastSource::Background
            }
            _ => ToastSource::Input,
        };
        if matches!(
            event,
            AppEvent::Key(_)
                | AppEvent::Paste(_)
                | AppEvent::Mouse(MouseEvent {
                    kind: MouseEventKind::Down(_),
                    ..
                })
        ) {
            self.release_seen_failure();
        }
        match event {
            AppEvent::Key(key) => self.on_key(key),
            AppEvent::Paste(text) => self.on_paste(&text),
            AppEvent::Shutdown => self.should_quit = true,
            AppEvent::Mouse(mouse) => self.on_mouse(mouse),
            AppEvent::Timer => {
                self.sample_prices(now_epoch());
                self.tick_candles();
                self.recenter_chain();
                if self.instrument_reload_due(now_epoch()) {
                    data::spawn_load_instruments(self.uuid.clone(), self.events_tx.clone());
                }
            }

            AppEvent::Resize => {
                self.clear_chart_hovers();
                self.hit.borrow_mut().invalidate();
                self.drag_split = None;
            }
            AppEvent::Ws(event) => self.on_ws(event),
            AppEvent::Data(event) => {
                self.reporting_write = event.is_write_result();
                if self.reporting_write {
                    self.writes_in_flight = self.writes_in_flight.saturating_sub(1);
                }
                self.on_data(event);
                self.reporting_write = false;
            }
            AppEvent::Session(change) => self.session_change = Some(change),
        }
        self.toast_source = ToastSource::Input;
    }

    /// Whether a new instrument list was published since this last returned true.
    fn instrument_reload_due(&mut self, now: u64) -> bool {
        let cutoff = last_publication_cutoff(now);
        let due = cutoff > self.instrument_master_cutoff;
        if due {
            self.instrument_master_cutoff = cutoff;
        }
        due
    }

    #[expect(
        clippy::too_many_lines,
        reason = "exhaustive event dispatch keeps each variant and its effects together"
    )]
    pub(in crate::tui::app) fn on_data(&mut self, event: DataEvent) {
        match event {
            DataEvent::Circuits { token, result } => match result {
                Ok(limits) => {
                    self.circuits_inflight.remove(&token);
                    self.circuits.insert(token, limits);
                }

                Err(err) => self.handle_data_error(err),
            },
            DataEvent::Positions(Ok(positions)) => {
                self.positions = Some(positions);
                self.regroup_positions();
                self.reconcile_chart_target();
                self.sync_subscriptions();
            }
            DataEvent::Auctions(Ok(auctions)) => {
                self.auctions = Some(auctions);
                self.bids.auctions_error = None;
                self.reconcile_bids();
                self.sync_subscriptions();
            }
            DataEvent::Bids(bids::Event::Instruments { section, result }) => {
                if let Err(error) = &result {
                    self.handle_data_error(format!("{}: {error}", section.title()));
                }
                self.bids.set_instruments(section, result);
                self.reconcile_bids();
            }
            DataEvent::Marketwatch(event) => self.on_marketwatch(event),
            DataEvent::Bids(bids::Event::CalendarFailed(error)) => {
                self.toast_error(format!("upcoming IPOs: {error}"));
            }
            DataEvent::Bids(bids::Event::Applications(result)) => {
                if let Err(error) = &result {
                    self.handle_data_error(format!("IPO applications: {error}"));
                }
                self.bids.set_applications(result);
                self.reconcile_bids();
            }
            DataEvent::ExternalLink(Ok(url)) => {
                self.toast(ToastLevel::Info, format!("browser launch started: {url}"));
            }
            DataEvent::ExternalLink(Err(error)) => self.toast_error(error),
            DataEvent::Holdings(Ok(holdings)) => {
                self.holdings = Some(holdings);
                self.holdings_error = None;
                self.holdings_gen += 1;
                self.reconcile_book(Book::Holdings);
                self.reconcile_chart_target();
                self.sync_subscriptions();
            }

            DataEvent::MfHoldings(Ok(mf_holdings)) => {
                self.mf_holdings = Some(mf_holdings);
                self.mf_gen += 1;
                self.reconcile_book(Book::Mf);
            }
            DataEvent::Orders(Ok(orders)) => {
                self.reconcile_marked_orders(&orders);
                self.orders = Some(orders);
                self.orders_gen += 1;
                self.reconcile_book(Book::Orders);
                self.reconcile_chart_target();
                self.sync_subscriptions();
            }
            DataEvent::Margins(Ok(funds)) => {
                self.margin_available = Some(data::funds_margin_available(&funds));
                self.funds = Some(*funds);
            }
            DataEvent::Profile(Ok(profile)) => {
                self.profile = Some(*profile);
            }
            DataEvent::UpdateAvailable(notice) => {
                if notice.announce {
                    self.toast(
                        ToastLevel::Info,
                        format!("kite {} is available: {}", notice.latest.tag(), notice.hint),
                    );
                }
                self.update_available = Some(notice.latest);
            }
            DataEvent::Gtts(Ok(gtts)) => {
                self.books
                    .gtt_marks
                    .retain(|id| gtts.iter().any(|gtt| gtt.id == *id));
                self.gtts = Some(gtts);
                self.gtts_gen += 1;
                self.reconcile_book(Book::Gtt);
            }

            DataEvent::Alerts {
                sequence,
                result: Ok(alerts),
            } => {
                if sequence <= self.alerts_applied {
                    return;
                }
                self.alerts_applied = sequence;

                let triggered = self.triggers_since_last_fetch(&alerts);
                self.books
                    .alert_marks
                    .retain(|uuid| alerts.iter().any(|alert| alert.uuid == *uuid));
                self.set_alerts(alerts);
                self.reconcile_book(Book::Alerts);
                for message in triggered {
                    self.toast(ToastLevel::Success, message);

                    eprint!("\x07");
                }

                if let Some(state) = self.alert_history.as_ref()
                    && !self
                        .alert_list()
                        .iter()
                        .any(|alert| alert.uuid == state.uuid)
                {
                    self.alert_history = None;
                }
            }
            DataEvent::AlertHistory {
                uuid,
                request,
                result,
            } => self.on_alert_history(&uuid, request, result),

            DataEvent::ScreenerPresets(result) => self.on_screener_presets(result),
            DataEvent::Movers(result) => self.on_movers(result),
            DataEvent::AlertStatusSet {
                uuid,
                status,
                confirmed,
                result,
            } => {
                if confirmed {
                    self.pending_action = false;
                }
                self.alert_status_pending.remove(&uuid);
                if result.is_ok() {
                    let mut alerts = self.alert_list().to_vec();
                    if let Some(alert) = alerts.iter_mut().find(|alert| alert.uuid == uuid) {
                        alert.status = status;
                    }
                    self.set_alerts(alerts);
                    self.reconcile_book(Book::Alerts);
                }
                self.on_alert_result(
                    if status == kiteconnect::AlertStatus::Enabled {
                        "enabled"
                    } else {
                        "disabled"
                    },
                    None,
                    result,
                );
            }
            DataEvent::AlertCreated { request, result } => {
                self.on_alert_result("created", Some(request), result);
            }
            DataEvent::AlertModified { request, result } => {
                self.on_alert_result("updated", request, result);
            }

            DataEvent::AlertDeleted(result) => {
                self.pending_action = false;
                self.on_alert_result("deleted", None, result);
            }
            DataEvent::AlertsDeleted(result) => {
                self.pending_action = false;
                self.on_alerts_deleted(result);
            }
            DataEvent::GttsDeleted(result) => {
                self.pending_action = false;
                let level = if result.failures.is_empty() {
                    ToastLevel::Success
                } else {
                    ToastLevel::Error
                };
                self.toast(level, result.summary("GTT", "GTTs", "deleted"));
                data::spawn_refresh_gtts(self.client.clone(), self.events_tx.clone());
            }
            DataEvent::MarginPreview { seq, result } => {
                if let Some(Modal::Confirm(state)) = self.modals.last_mut()
                    && state.preview_seq == Some(seq)
                {
                    state.margin = Some(result);
                }
            }

            DataEvent::OrderHistory { request, result } => {
                if let Some(Modal::OrderDetail(state)) = self.modals.last_mut()
                    && state.request == request
                {
                    state.history = Some(result);
                }
            }
            DataEvent::GttDeleted(result) => {
                self.pending_action = false;
                match result {
                    Ok(trigger_id) => {
                        self.toast(ToastLevel::Success, format!("GTT deleted: {trigger_id}"));
                        data::spawn_refresh_gtts(self.client.clone(), self.events_tx.clone());
                    }
                    Err(err) => {
                        self.toast(
                            ToastLevel::Error,
                            format!("GTT deletion request failed: {err}"),
                        );
                        data::spawn_refresh_gtts(self.client.clone(), self.events_tx.clone());
                    }
                }
            }
            DataEvent::Instruments(Ok(store)) => {
                self.instruments_error = None;

                self.watch.enrich(&store);
                self.refresh_search_results(Some(&store));
                self.toast(
                    ToastLevel::Info,
                    format!("instrument master loaded ({} instruments)", store.len()),
                );
                self.instruments = Some(store);
                self.regroup_positions();
                self.rebuild_chain(PaneId::DerivativesChain);

                if matches!(self.modals.last(), Some(Modal::Palette(_)))
                    && let Some(Modal::Palette(mut state)) = self.modals.pop()
                {
                    let identity = state.selected_identity();
                    self.rebuild_palette(&mut state, identity);
                    self.modals.push(Modal::Palette(state));
                }
            }
            DataEvent::Instruments(Err(err)) => {
                self.instruments_error = Some(err.clone());
                self.handle_data_error(err);
            }
            DataEvent::Alerts {
                sequence,
                result: Err(err),
            } => {
                if sequence > self.alerts_applied {
                    self.alerts_applied = sequence;
                    self.handle_data_error(err);
                }
            }
            DataEvent::Holdings(Err(err)) => {
                self.holdings_error = Some(err.clone());
                self.handle_data_error(err);
            }
            DataEvent::Profile(Err(err)) => {
                self.profile_failed = true;
                self.handle_data_error(err);
            }
            DataEvent::Positions(Err(err))
            | DataEvent::MfHoldings(Err(err))
            | DataEvent::Orders(Err(err))
            | DataEvent::Margins(Err(err))
            | DataEvent::Gtts(Err(err)) => self.handle_data_error(err),
            DataEvent::Auctions(Err(err)) => {
                self.bids.auctions_error = Some(err.clone());
                self.handle_data_error(err);
            }
            DataEvent::Candles {
                token,
                interval,
                result,
            } => {
                let key = SeriesKey::new(token, interval);
                self.candle_requests.finish(key, result.is_ok());
                match result {
                    Ok(candles) => self.store_candles(key, candles),
                    Err(err) => self.handle_data_error(err),
                }

                self.pump_candles();
            }
            DataEvent::OrderPlaced(result) => self.on_order_result("placed", result),
            DataEvent::OrderModified(result) => self.on_order_result(
                "modified",
                result.map(|order_id| OrderReply {
                    order_id,
                    switched_to_amo: false,
                    slice_problems: None,
                }),
            ),
            DataEvent::PositionConverted(result) => self.on_position_conversion(result),
            DataEvent::HoldingsAuthorised(result) => self.on_holdings_authorised(result),
            DataEvent::OrdersCancelled(result) => self.on_orders_cancelled(&result),
            DataEvent::GttPlaced(result) => self.on_gtt_result("placed", result),
            DataEvent::GttModified(result) => self.on_gtt_result("modified", result),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{
        char_key, char_key_code, holding, master_inst, sample_order, test_app,
    };
    use super::super::{KeyCode, KeyEvent, KeyModifiers, Modal, Side};
    use crate::tui::data::DataEvent;
    use crate::tui::event::AppEvent;
    use crate::tui::instruments::InstrumentStore;
    use crate::tui::workspace::PaneId;
    use kiteconnect::OrderType;
    use kiteconnect::ticker::TickerEvent;
    use std::sync::Arc;

    #[test]
    fn a_newer_release_toasts_only_when_announced_and_always_marks_the_header() {
        use crate::app::release::Version;
        use crate::tui::update::Notice;
        let latest = Version::parse("9.0.0").unwrap();
        for announce in [true, false] {
            let mut app = test_app();
            let before = app.toasts().len();
            app.on_event(AppEvent::Data(DataEvent::UpdateAvailable(Notice {
                latest,
                announce,
                hint: "run kite upgrade",
            })));
            assert_eq!(app.update_available, Some(latest));
            let toasts: Vec<_> = app
                .toasts()
                .iter()
                .skip(before)
                .map(|t| t.text.as_str())
                .collect();
            if announce {
                assert_eq!(toasts, ["kite v9.0.0 is available: run kite upgrade"]);
            } else {
                assert!(toasts.is_empty(), "{toasts:?}");
            }
        }
    }

    #[test]
    fn a_trend_takes_only_this_connections_prices_in_market_hours() {
        use super::super::test_support::ltp_tick;
        const WEDNESDAY_0930: u64 = 1_791_345_600;
        const EVENING: u64 = WEDNESDAY_0930 + 9 * 3600;
        let mut app = test_app();
        app.instruments = Some(Arc::new(InstrumentStore::new(vec![master_inst(
            "NSE", "NSE", "INFY", 408_065,
        )])));
        let newest = |app: &super::super::App| {
            app.price_trails
                .get(408_065)
                .map(|trail| trail[9])
                .filter(|price| !price.is_nan())
        };
        let price = |ltp| AppEvent::Ws(TickerEvent::Ticks(vec![ltp_tick(408_065, ltp)]));

        app.on_event(price(1520.5));
        app.sample_prices(WEDNESDAY_0930);
        assert_eq!(newest(&app), None, "the ticker is not connected");

        app.on_event(AppEvent::Ws(TickerEvent::Connected));
        app.sample_prices(WEDNESDAY_0930 + 30);
        assert_eq!(newest(&app), None, "the price is from before the reconnect");

        app.on_event(price(1521.0));
        app.sample_prices(WEDNESDAY_0930 + 60);
        assert_eq!(newest(&app), Some(1521.0));

        app.sample_prices(EVENING);
        assert_eq!(newest(&app), None, "NSE is closed");
    }

    #[test]
    fn a_holdings_load_error_stays_until_holdings_load() {
        let mut app = test_app();
        let error = "kite API error NetworkException (HTTP 429): Too many requests";
        app.on_event(AppEvent::Data(DataEvent::Holdings(Err(error.to_string()))));
        assert_eq!(app.holdings_error.as_deref(), Some(error));
        assert!(app.holdings.is_none());
        app.on_event(AppEvent::Data(DataEvent::Holdings(Ok(vec![holding(
            "INFY", 408_065, 100.0, 110.0, 100.0, 5,
        )]))));
        assert!(app.holdings_error.is_none());
        assert_eq!(app.holdings.as_ref().map(Vec::len), Some(1));
    }

    #[test]
    fn the_instrument_list_reloads_when_a_new_one_is_published() {
        // Wednesday 2026-10-07 in IST.
        const MIDNIGHT: u64 = 1_791_345_600 - 9 * 3600 - 1800;
        const HOUR: u64 = 3600;
        let mut app = test_app();
        app.instrument_master_cutoff = super::last_publication_cutoff(MIDNIGHT + 6 * HOUR + 1800);

        assert!(!app.instrument_reload_due(MIDNIGHT + 7 * HOUR - 1));
        assert!(app.instrument_reload_due(MIDNIGHT + 7 * HOUR), "07:00");
        assert!(!app.instrument_reload_due(MIDNIGHT + 7 * HOUR + 1));
        assert!(
            !app.instrument_reload_due(MIDNIGHT + 24 * HOUR),
            "midnight publishes nothing"
        );
        assert!(app.instrument_reload_due(MIDNIGHT + 31 * HOUR));
    }

    #[tokio::test]
    async fn a_new_publication_always_dispatches_an_instrument_reload() {
        if std::env::var_os("KITE_TEST_ISOLATED_RELOAD").is_none() {
            let directory =
                std::env::temp_dir().join(format!("kite-reload-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&directory).unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .env_clear()
                .env("KITE_TEST_ISOLATED_RELOAD", "1")
                .env("HOME", &directory)
                .env("USERPROFILE", &directory)
                .env("LOCALAPPDATA", &directory)
                .env("APPDATA", &directory)
                .env("XDG_CACHE_HOME", &directory)
                .env("XDG_CONFIG_HOME", &directory)
                .env("XDG_DATA_HOME", &directory)
                .env("XDG_STATE_HOME", &directory)
                .env("CARGO_HOME", directory.join("cargo"))
                .env("RUSTUP_HOME", directory.join("rustup"))
                .env("MISE_DATA_DIR", directory.join("mise"))
                .args([
                    "--exact",
                    "tui::app::events::tests::a_new_publication_always_dispatches_an_instrument_reload",
                    "--nocapture",
                ])
                .output()
                .unwrap();
            std::fs::remove_dir_all(&directory).unwrap();
            assert!(
                output.status.success(),
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let mut app = test_app();
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        app.events_tx = tx;

        app.uuid = "invalid\n".into();
        app.instrument_master_cutoff = 0;

        app.on_event(AppEvent::Timer);
        assert_ne!(app.instrument_master_cutoff, 0);
        let event = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("the reload must produce a result")
            .unwrap();
        assert!(matches!(event, AppEvent::Data(DataEvent::Instruments(_))));
        app.on_event(event);

        app.on_event(AppEvent::Timer);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(20), rx.recv())
                .await
                .is_err(),
            "the same publication must not dispatch another reload"
        );
    }

    #[tokio::test]
    async fn a_late_order_history_reply_does_not_fill_another_order() {
        let mut app = test_app();
        let mut first = sample_order("COMPLETE");
        first.order_id = "FIRST".into();
        let mut second = sample_order("COMPLETE");
        second.order_id = "SECOND".into();
        app.orders = Some(vec![first.clone(), second.clone()]);
        app.show_pane(PaneId::OrdersBook);
        let open = |app: &mut super::super::App, order_id: &str| {
            let row = app
                .orders_order_in(PaneId::OrdersBook)
                .iter()
                .position(|&i| app.orders.as_ref().unwrap()[i].order_id == order_id)
                .expect("the order is listed");
            app.set_selection(row);
            app.on_key(char_key_code(KeyCode::Enter));
            let Some(Modal::OrderDetail(state)) = app.modals.last() else {
                panic!("Enter opens the order detail");
            };
            assert_eq!(state.order.order_id, order_id);
            state.request.clone()
        };

        let first_request = open(&mut app, "FIRST");
        app.on_key(char_key_code(KeyCode::Esc));
        let second_request = open(&mut app, "SECOND");

        app.on_data(DataEvent::OrderHistory {
            request: first_request,
            result: Ok(vec![first]),
        });
        let Some(Modal::OrderDetail(state)) = app.modals.last() else {
            panic!("SECOND is still open");
        };
        assert!(state.history.is_none(), "FIRST's fills landed on SECOND");

        app.on_data(DataEvent::OrderHistory {
            request: second_request,
            result: Ok(vec![second]),
        });
        let Some(Modal::OrderDetail(state)) = app.modals.last() else {
            panic!("SECOND is still open");
        };
        assert!(matches!(&state.history, Some(Ok(rows)) if rows[0].order_id == "SECOND"));
    }

    #[test]
    fn auction_data_clamps_selection_and_opens_a_fixed_sell_ticket() {
        let mut app = test_app();
        app.instruments = Some(Arc::new(InstrumentStore::new(vec![master_inst(
            "NSE", "NSE", "INFY", 408_065,
        )])));
        app.set_pane(PaneId::InvestBids);
        app.bids_pane
            .set_section(crate::tui::bids::Section::Auctions);
        app.on_data(DataEvent::Auctions(Ok(vec![{
            let mut row = crate::tui::data::test_models::auction();
            let holding = holding("INFY", 408_066, 1500.0, 1523.4, 1510.0, 7);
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
            row.auction_number = "AUC-42".to_string();
            row
        }])));

        app.press(KeyCode::Char('G'));
        assert_eq!(app.bids_row_keys().len(), 1);
        assert_eq!(app.pane_row(PaneId::InvestBids), 0);

        app.ticket_prefs.insert(
            crate::tui::app::segment_class("NSE"),
            crate::tui::app::TicketPrefs {
                product: 1,
                autoslice: true,
                order_type: OrderType::Market,
                validity: 1,
                validity_ttl: 0,
            },
        );
        app.on_key(char_key('s'));
        let Some(Modal::Ticket(ticket)) = app.modals.last() else {
            panic!("auction sell must open an order ticket");
        };
        assert!(ticket.is_auction());
        assert_eq!(ticket.side, Side::Sell);
        assert_eq!(ticket.instrument_token, 408_066);
        assert_eq!(ticket.qty, "7");
        assert_eq!(ticket.order_type, OrderType::Limit);
        assert_eq!(ticket.product, 0);
        assert_eq!(ticket.validity, 0);
    }

    #[test]
    fn ipo_application_navigation_reaches_the_oldest_application() {
        let mut app = test_app();
        app.set_pane(PaneId::InvestBids);
        app.bids_pane.set_section(crate::tui::bids::Section::Ipo);
        app.bids_pane.focus_applications();
        app.on_data(DataEvent::Bids(crate::tui::bids::Event::Applications(Ok(
            (0..4)
                .map(|index| crate::tui::bids::Application {
                    symbol: format!("IPO{index}"),
                    ..Default::default()
                })
                .collect(),
        ))));

        for _ in 0..4 {
            app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        assert_eq!(app.bids_row_keys().len(), 4);
        assert_eq!(app.pane_row(PaneId::InvestBids), 3);
    }

    #[test]
    fn rest_quote_caches_circuits_on_success_and_retries_failures_after_reconnect() {
        let mut app = test_app();
        app.circuits_inflight.insert(408_065);
        app.on_event(AppEvent::Data(DataEvent::Circuits {
            token: 408_065,
            result: Ok(Some((100.0, 200.0))),
        }));
        assert_eq!(app.circuits.get(&408_065), Some(&Some((100.0, 200.0))));
        assert!(
            !app.circuits_inflight.contains(&408_065),
            "token must be cleared from the inflight set once its fetch lands"
        );

        app.circuits_inflight.insert(999);
        app.on_event(AppEvent::Data(DataEvent::Circuits {
            token: 999,
            result: Ok(None),
        }));
        assert_eq!(app.circuits.get(&999), Some(&None));
        assert!(!app.circuits_inflight.contains(&999));
        app.circuits_inflight.insert(1000);
        app.on_event(AppEvent::Data(DataEvent::Circuits {
            token: 1000,
            result: Err("quote request failed".into()),
        }));
        assert!(!app.circuits.contains_key(&1000), "a failure is not cached");
        assert!(app.circuits_inflight.contains(&1000));
        app.on_event(AppEvent::Ws(TickerEvent::Connected));
        assert!(
            app.circuits_inflight.is_empty(),
            "a reconnect clears failed fetches so they are retried"
        );
    }
}
