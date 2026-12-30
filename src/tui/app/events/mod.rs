mod results;
mod websocket;

use super::charts::now_epoch;
use super::notifications::ToastSource;
use super::{App, Book, Modal, ToastLevel};
use crate::tui::bids;
use crate::tui::candles::SeriesKey;
use crate::tui::data::{self, DataEvent, OrderReply};
use crate::tui::event::AppEvent;
use crate::tui::format;
use crate::tui::instruments::InstrumentStore;
use crate::tui::workspace::PaneId;
use crossterm::event::{MouseEvent, MouseEventKind};
use std::sync::Arc;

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
            AppEvent::Key(..)
                | AppEvent::Paste(_)
                | AppEvent::Mouse(
                    MouseEvent {
                        kind: MouseEventKind::Down(_),
                        ..
                    },
                    _
                )
        ) {
            self.release_seen_failure();
            self.drop_waiting_confirm();
        }
        match event {
            AppEvent::Key(key, at) => self.on_terminal_key(key, at),
            AppEvent::ConfirmDue(id) => self.settle_confirm(id),
            AppEvent::Paste(text) => self.on_paste(&text),
            AppEvent::Shutdown => {
                self.drop_waiting_confirm();
                self.should_quit = true;
            }
            AppEvent::Mouse(mouse, at) => self.on_terminal_mouse(mouse, at),
            AppEvent::Timer => {
                self.sample_prices(now_epoch());
                self.tick_candles();
                self.pump_watch_read();
                self.recenter_chain();
                self.ensure_circuits();
                self.refresh_after_postback();
                if self.instrument_reload.start_if_due(now_epoch()) {
                    data::spawn_load_instruments(self.uuid.clone(), self.events_tx.clone());
                }
            }

            AppEvent::Resize => {
                self.clear_chart_hovers();
                self.hit.borrow_mut().invalidate();
                self.drag_split = None;
            }
            AppEvent::Ws(event) => self.on_ws(event),
            AppEvent::Data(event) => self.on_data(event),
            AppEvent::Session(change) => {
                self.drop_waiting_confirm();
                self.session_change = Some(change);
            }
        }
        self.toast_source = ToastSource::Input;
    }

    #[expect(
        clippy::too_many_lines,
        reason = "exhaustive event dispatch keeps each variant and its effects together"
    )]
    pub(in crate::tui::app) fn on_data(&mut self, event: DataEvent) {
        match event {
            DataEvent::Circuits { tokens, result } => self.on_circuits(&tokens, result),
            DataEvent::PolledPrices { asked_at, prices } => {
                self.take_polled_prices(asked_at, &prices);
            }
            DataEvent::Refreshed { asked_at, book } => {
                let kind = std::mem::discriminant(&*book);
                if self
                    .books_asked_at
                    .get(&kind)
                    .is_some_and(|shown| asked_at < *shown)
                {
                    return;
                }
                // An error shows nothing, so an older answer is still news.
                if !book.is_failed_book() {
                    self.books_asked_at.insert(kind, asked_at);
                    match *book {
                        DataEvent::Gtts(_) => self.gtt_writes.refreshed(),
                        DataEvent::Orders(_) => self.order_writes.refreshed(),
                        _ => {}
                    }
                }
                self.on_data(*book);
            }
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
            DataEvent::Orders(Ok(mut orders)) => {
                self.keep_newer_orders(&mut orders);
                self.reconcile_marked_orders(&orders);
                self.orders = Some(orders);
                self.orders_gen += 1;
                self.refresh_modify_review();
                self.reconcile_book(Book::Orders);
                self.reconcile_chart_target();
                self.sync_subscriptions();
            }
            DataEvent::Margins(Ok(funds)) => {
                self.margin_available = Some(data::funds_margin_available(&funds));
                self.funds = Some(*funds);
                self.funds_read_at = Some(now_epoch());
                self.funds_failed = false;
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
                self.link_gtts();
            }

            DataEvent::Alerts {
                sequence,
                result: Ok(alerts),
            } => {
                if sequence <= self.alerts_applied {
                    return;
                }
                self.alerts_applied = sequence;
                self.alert_writes.refreshed();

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
                self.alert_writes.answered(&uuid);
                if result.is_ok() {
                    self.alert_writes.shown(&uuid);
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
            DataEvent::AlertModified {
                uuid,
                request,
                result,
            } => {
                self.alert_writes.answered(&uuid);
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
                self.instrument_reload.finished(true, now_epoch());
                self.toast(
                    ToastLevel::Info,
                    format!("instrument master loaded ({} instruments)", store.len()),
                );
                self.instruments_stand_in = false;
                self.use_instruments(store);
            }
            // Today's list may have loaded meanwhile.
            DataEvent::SavedInstruments(store, saved) => {
                if self.instruments.is_none() {
                    self.toast(
                        ToastLevel::Info,
                        format!(
                            "using the instrument list saved on {} IST until today's loads",
                            format::datetime_ist_string(saved)
                        ),
                    );
                    self.instruments_stand_in = true;
                    self.use_instruments(store);
                }
            }
            DataEvent::Instruments(Err(err)) => {
                self.instruments_error = Some(err.clone());
                self.instrument_reload.finished(false, now_epoch());
                self.handle_data_error(err);
            }
            DataEvent::Alerts {
                sequence,
                result: Err(err),
            } => {
                if sequence > self.alerts_applied {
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
            DataEvent::Margins(Err(err)) => {
                self.funds_failed = true;
                self.handle_data_error(err);
            }
            DataEvent::Positions(Err(err))
            | DataEvent::MfHoldings(Err(err))
            | DataEvent::Orders(Err(err))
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
            DataEvent::OrderPlaced(result) => {
                self.placed_ticket = None;
                self.on_order_result("placed", result);
            }
            DataEvent::AmoNeeded => self.on_amo_needed(),
            DataEvent::OrderModified(result) => {
                self.order_writes.all_answered();
                self.book_changed(&DataEvent::Orders(Ok(Vec::new())));
                self.on_order_result(
                    "modified",
                    result.map(|order_id| OrderReply {
                        order_id,
                        slice_problems: None,
                    }),
                );
            }
            DataEvent::PositionConverted(result) => self.on_position_conversion(result),
            DataEvent::HoldingsAuthorised(result) => self.on_holdings_authorised(result),
            DataEvent::OrdersCancelled(result) => self.on_orders_cancelled(&result),
            DataEvent::GttPlaced(result) => self.on_gtt_result("placed", result),
            DataEvent::GttModified(result) => {
                self.gtt_writes.all_answered();
                self.book_changed(&DataEvent::Gtts(Ok(Vec::new())));
                self.on_gtt_result("modified", result);
            }
        }
    }

    fn use_instruments(&mut self, store: Arc<InstrumentStore>) {
        self.watch.enrich(&store);
        self.refresh_search_results(Some(&store));
        self.instruments = Some(store);
        self.regroup_positions();
        self.link_gtts();
        self.rebuild_chain(PaneId::DerivativesChain);

        if matches!(self.modals.last(), Some(Modal::Palette(_)))
            && let Some(Modal::Palette(mut state)) = self.modals.pop()
        {
            let identity = state.selected_identity();
            self.rebuild_palette(&mut state, identity);
            self.modals.push(Modal::Palette(state));
        }
    }

    /// Kite answered a change to a book of this kind. An answer to an earlier
    /// read of it can be from before the change, so it is not shown.
    fn book_changed(&mut self, kind: &DataEvent) {
        self.books_asked_at
            .insert(std::mem::discriminant(kind), std::time::Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{
        char_key, char_key_code, holding, master_inst, sample_order, test_app,
    };
    use super::super::{InstrumentReload, KeyCode, KeyEvent, KeyModifiers, Modal, Side};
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
        const SATURDAY_0930: u64 = WEDNESDAY_0930 + 3 * 86_400;
        let mut app = test_app();
        app.instruments = Some(Arc::new(InstrumentStore::new(vec![
            master_inst("NSE", "NSE", "INFY", 408_065),
            master_inst("NSE", "NSE", "RELIANCE", 738_561),
        ])));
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

        app.sample_prices(SATURDAY_0930);
        assert_eq!(newest(&app), None, "nothing says that NSE trades today");
        // Only the packet of one other instrument, in full mode, carries a time.
        let mut trade = ltp_tick(738_561, 1300.0);
        trade.last_trade_time = Some(u32::try_from(SATURDAY_0930).unwrap());
        app.on_event(AppEvent::Ws(TickerEvent::Ticks(vec![trade])));
        app.on_event(price(1522.0));
        app.sample_prices(SATURDAY_0930 + 60);
        assert_eq!(newest(&app), Some(1522.0), "NSE trades this Saturday");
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
    fn a_saved_list_serves_until_todays_loads() {
        let list = |symbol: &str| {
            let stock = crate::tui::app::test_support::master_inst("NSE", "NSE", symbol, 1);
            std::sync::Arc::new(InstrumentStore::new(vec![stock]))
        };
        let has = |app: &super::super::App, symbol: &str| {
            let store = app.instruments.as_ref().unwrap();
            !store.by_exact_symbol(symbol).is_empty()
        };
        let mut app = test_app();
        app.on_data(DataEvent::Instruments(Err("timed out".into())));
        app.on_data(DataEvent::SavedInstruments(list("OLD"), 1_798_600_000));
        assert!(has(&app, "OLD"));
        assert!(app.toasts().back().unwrap().text.contains("saved on 2026-"));
        // The download is still due again, and an order form says why a contract is missing.
        assert!(app.instruments_error.is_some());
        assert!(app.order_specs(1).is_none(), "its lot size may be old");
        assert!(app.toasts().back().unwrap().text.contains("did not load"));
        assert!(
            app.instrument_reload
                .start_if_due(crate::tui::app::now_epoch() + 60)
        );

        app.on_data(DataEvent::Instruments(Ok(list("NEW"))));
        assert!(app.instruments_error.is_none());
        app.on_data(DataEvent::SavedInstruments(list("OLD"), 1_798_600_000));
        assert!(has(&app, "NEW"), "an older list never replaces today's");
        assert!(app.order_specs(1).is_some());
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
        app.instrument_reload = InstrumentReload::started(86_400);
        app.instrument_reload.finished(true, 86_400);

        app.on_event(AppEvent::Timer);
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

        app.instrument_reload.finished(false, 0);
        app.on_event(AppEvent::Timer);
        let retry = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv()).await;
        assert!(
            matches!(
                retry,
                Ok(Some(AppEvent::Data(DataEvent::Instruments(Err(_)))))
            ),
            "a failed load is retried: {retry:?}"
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
    fn a_circuits_reply_clears_its_tokens_and_a_reconnect_ends_the_backoff() {
        let mut app = test_app();
        app.circuits_inflight.extend([408_065, 999, 1000]);
        app.on_event(AppEvent::Data(DataEvent::Circuits {
            tokens: vec![1000],
            result: Err("quote request failed".into()),
        }));
        assert!(!app.circuits.contains_key(&1000), "a failure is not cached");
        assert!(!app.circuits_inflight.contains(&1000));
        assert_eq!(app.circuit_failures, 1);

        app.on_event(AppEvent::Ws(TickerEvent::Connected));
        assert_eq!(app.circuit_failures, 0);
        assert_eq!(
            app.circuits_inflight.len(),
            2,
            "a reconnect does not repeat a request that is still out"
        );

        app.on_event(AppEvent::Data(DataEvent::Circuits {
            tokens: vec![408_065, 999],
            result: Ok([(408_065, (100.0, 200.0))].into()),
        }));
        assert_eq!(app.circuits.get(&408_065), Some(&Some((100.0, 200.0))));
        assert_eq!(app.circuits.get(&999), Some(&None), "not in the reply");
        assert!(app.circuits_inflight.is_empty());
    }
}
