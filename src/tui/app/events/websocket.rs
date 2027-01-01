use super::super::charts::{candle_bucket, in_session_now, now_epoch, tick_event_epoch};
use super::super::{App, FLASH_TTL, ToastLevel};
use crate::tui::data::{self, DataEvent, Order};
use crate::tui::event::WsState;
use crate::tui::format;
use crate::tui::ticks;
use kiteconnect::ticker::{CloseReason, Tick, TickerEvent};
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// Whether the ticker keeps this instrument's price current. A tick from before a
/// dropped connection only says what the price was then.
fn ltp_is_live(ws_state: WsState, stale: &HashSet<u32>, token: u32) -> bool {
    ws_state == WsState::Connected && !stale.contains(&token)
}

/// Whether an order was read before `shown`. Fills only grow, and a closed
/// order never opens again.
fn is_behind(order: &Order, shown: &Order) -> bool {
    order.filled_quantity < shown.filled_quantity
        || (data::order_is_open(order) && !data::order_is_open(shown))
        || order
            .exchange_update_timestamp
            .zip(shown.exchange_update_timestamp)
            .is_some_and(|(order, shown)| order < shown)
}

impl App {
    pub(in crate::tui::app) fn on_ws(&mut self, event: TickerEvent) {
        match event {
            TickerEvent::Ticks(ticks) => {
                for tick in ticks {
                    self.on_tick(tick);
                }
            }
            TickerEvent::Connected => {
                let reconnected = self.ws_state == WsState::Reconnecting;
                if reconnected {
                    self.refetch_charts();
                }
                self.ws_state = WsState::Connected;
                self.candles.forget_volume_totals();
                // Keep the display cache, but require a price from this connection for GTTs.
                self.stale_ltps = self.ticks.keys().copied().collect();
                self.circuit_failures = 0;
                if reconnected {
                    self.refresh_circuits();
                } else {
                    self.ensure_circuits();
                }
            }
            TickerEvent::Reconnecting { reason, .. } => {
                self.lose_ticker(WsState::Reconnecting);
                self.toast_error(reason);
            }
            TickerEvent::OrderUpdate(value) => {
                self.toast(
                    ToastLevel::Info,
                    format!("order update: {} {}", value.tradingsymbol, value.status),
                );
                self.take_order_update(*value);
                self.refresh_after_postback();
            }
            TickerEvent::InvalidOrderUpdate { error, .. } => {
                self.toast_error(format!("order update could not be decoded: {error}"));
            }
            TickerEvent::Closed(reason) => {
                self.lose_ticker(WsState::Closed);
                match reason {
                    CloseReason::AuthRejected(_) => self.expire_session(),

                    reason if self.ws_fatal.is_none() => {
                        let message = reason.to_string();
                        self.ws_fatal = Some(message.clone());
                        self.toast(ToastLevel::Error, message);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// Puts an order update in the book, as the refresh after it can be late.
    fn take_order_update(&mut self, update: Order) {
        self.postback_refresh_due = true;
        // A sale changes what Holdings has left to sell.
        self.postback_holdings_due |= matches!(update.product.as_str(), "CNC" | "MTF");
        let Some(orders) = &mut self.orders else {
            return;
        };
        let Some(row) = orders
            .iter_mut()
            .find(|row| row.order_id == update.order_id)
            .filter(|row| data::order_is_open(row) && !is_behind(&update, row))
        else {
            return;
        };
        // A partial fill or a modify can come as UPDATE, which is not an order
        // status.
        if update.status != "UPDATE" {
            row.status = update.status;
            row.status_message = update.status_message;
        }
        row.order_type = update.order_type;
        row.quantity = update.quantity;
        row.price = update.price;
        row.trigger_price = update.trigger_price;
        row.average_price = update.average_price;
        row.filled_quantity = update.filled_quantity;
        row.pending_quantity = update.pending_quantity;
        row.cancelled_quantity = update.cancelled_quantity;
        row.exchange_update_timestamp = update
            .exchange_update_timestamp
            .or(row.exchange_update_timestamp);
        if let Some(orders) = self.orders.take() {
            self.on_data(DataEvent::Orders(Ok(orders)));
        }
    }

    /// An order update can pass a refresh that was asked for before it.
    pub(super) fn keep_newer_orders(&self, orders: &mut [Order]) {
        let known: HashMap<&str, &Order> = self
            .orders
            .iter()
            .flatten()
            .map(|order| (order.order_id.as_str(), order))
            .collect();
        for order in orders {
            if let Some(shown) = known.get(order.order_id.as_str())
                && is_behind(order, shown)
            {
                *order = Order::clone(shown);
            }
        }
    }

    /// Order updates come in bursts, so they share a refresh every 2 seconds.
    /// The last one of a burst still gets its own.
    pub(super) fn refresh_after_postback(&mut self) {
        let now = Instant::now();
        let recent = self
            .last_postback_refresh
            .is_some_and(|at| now.duration_since(at) < Duration::from_secs(2));
        if !self.postback_refresh_due || recent {
            return;
        }
        self.postback_refresh_due = false;
        self.last_postback_refresh = Some(now);
        data::spawn_refresh_orders(self.client.clone(), self.events_tx.clone());
        data::spawn_refresh_positions(self.client.clone(), self.events_tx.clone());
        if std::mem::take(&mut self.postback_holdings_due) {
            data::spawn_refresh_holdings(self.client.clone(), self.events_tx.clone());
        }
    }

    fn lose_ticker(&mut self, state: WsState) {
        // Each failed attempt to reconnect comes here too.
        if self.ws_state == WsState::Connected {
            self.ticker_lost_at = Some(Instant::now());
        }
        self.ws_state = state;
    }

    fn on_tick(&mut self, tick: Tick) {
        let token = tick.instrument_token;

        // A zero or missing price inherits the previous LTP during merge.
        if !self.stale_ltps.is_empty()
            && tick
                .last_price
                .is_some_and(|price| price.is_finite() && price > 0.0)
        {
            self.stale_ltps.remove(&token);
        }
        // Every other packet has the day's open, high, low and close.
        if tick.close.is_some() {
            self.price_only.remove(&token);
        } else {
            self.price_only.insert(token);
        }
        let wall_epoch = now_epoch();
        let event_epoch = tick_event_epoch(&tick);
        let tick_epoch = event_epoch.unwrap_or(wall_epoch);
        let trade_epoch = tick
            .last_trade_time
            .filter(|_| !tick.is_index)
            .map(u64::from);
        let vol_cum = tick.volume;
        let cached = match self.ticks.entry(token) {
            Entry::Occupied(mut entry) => {
                let existing = entry.get_mut();
                #[expect(
                    clippy::float_cmp,
                    reason = "any changed quote must flash, even below an epsilon"
                )]
                if let (Some(old), Some(new)) = (existing.last_price, tick.last_price)
                    && old != new
                    && new != 0.0
                {
                    let dir = if new > old { 1 } else { -1 };
                    self.flash.insert(token, (Instant::now(), dir));
                }
                ticks::merge(existing, tick);
                entry.into_mut()
            }
            Entry::Vacant(entry) => {
                let mut t = tick;
                ticks::discard_zero_prices(&mut t);
                entry.insert(t)
            }
        };
        let last_price = cached.last_price;

        let exchange = self
            .instruments
            .as_ref()
            .and_then(|store| store.by_token(token))
            .map(|instrument| instrument.exchange.as_str());

        let Some(exchange) = exchange else { return };
        if let Some(trade) = trade_epoch
            && matches!(format::weekday_ist(trade), 0 | 6)
            && format::exchange_hours_contain(exchange, trade)
        {
            match self.weekend_trades.get_mut(exchange) {
                Some(last) => *last = trade.max(*last),
                None => {
                    self.weekend_trades.insert(exchange.to_string(), trade);
                }
            }
        }
        let in_session = match event_epoch {
            Some(event) => format::exchange_hours_contain(exchange, event),
            None => in_session_now(
                exchange,
                wall_epoch,
                self.weekend_trades.get(exchange).copied(),
            ),
        };
        if let Some(price) = last_price
            && in_session
        {
            self.candles
                .fold_tick(token, price, vol_cum, |interval, last_epoch| {
                    candle_bucket(last_epoch, tick_epoch, interval, exchange)
                });
        }
    }

    pub(in crate::tui::app) fn sample_prices(&mut self, epoch: u64) {
        let (ws_state, stale) = (self.ws_state, &self.stale_ltps);
        self.price_trails.sample(epoch, &self.ticks, |token| {
            ltp_is_live(ws_state, stale, token)
                && self
                    .instruments
                    .as_ref()
                    .and_then(|store| store.by_token(token))
                    .is_some_and(|instrument| {
                        let last_trade = self.weekend_trades.get(&instrument.exchange).copied();
                        in_session_now(&instrument.exchange, epoch, last_trade)
                    })
        });
    }

    pub(in crate::tui::app) fn ltp_is_live(&self, token: u32) -> bool {
        ltp_is_live(self.ws_state, &self.stale_ltps, token)
    }

    /// Whether the last tick had more than a price, so the cached fields are current.
    pub(in crate::tui::app) fn quote_is_live(&self, token: u32) -> bool {
        self.ltp_is_live(token) && !self.price_only.contains(&token)
    }

    /// Puts the prices of a polled book over older ones that the ticker no longer
    /// keeps current, so every pane shows the newer price.
    pub(in crate::tui::app) fn take_polled_prices(
        &mut self,
        asked_at: Instant,
        prices: &[(u32, f64)],
    ) {
        // Kite may have answered before the last ticks came.
        if self
            .ticker_lost_at
            .is_some_and(|lost_at| asked_at < lost_at)
        {
            return;
        }
        for &(token, price) in prices {
            if self.ltp_is_live(token) {
                continue;
            }
            let Some(tick) = self.ticks.get_mut(&token) else {
                continue;
            };
            // Two books can hold the same instrument, and the slower answer is older.
            let newest = self.polled_at.entry(token).or_insert(asked_at);
            if asked_at < *newest {
                continue;
            }
            *newest = asked_at;
            ticks::take_polled_price(tick, price);
        }
    }

    pub fn tick(&self, token: u32) -> Option<&Tick> {
        self.ticks.get(&token)
    }

    pub fn live_ltp(&self, token: u32) -> Option<f64> {
        self.ticks.get(&token).and_then(|tick| tick.last_price)
    }

    /// The LTP to show for a row that Kite sent with `polled` as its price.
    pub fn ltp_or(&self, token: u32, polled: f64) -> f64 {
        self.live_ltp(token).unwrap_or(polled)
    }

    pub fn flash_dir(&self, token: u32) -> Option<i8> {
        self.flash
            .get(&token)
            .filter(|(at, _)| at.elapsed() < FLASH_TTL)
            .map(|(_, dir)| *dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::test_support::test_app;

    #[tokio::test]
    async fn the_last_order_update_of_a_burst_is_followed_by_a_refresh() {
        use crate::tui::app::test_support::{mock_app, sample_order};
        use crate::tui::event::AppEvent;

        let server = httpmock::MockServer::start_async().await;
        let orders = server
            .mock_async(|when, then| {
                when.path("/orders");
                then.status(200)
                    .json_body(serde_json::json!({"status": "success", "data": []}));
            })
            .await;
        let (mut app, mut events) = mock_app(&server);
        let mut wait_for_orders = async || {
            loop {
                let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
                    .await
                    .expect("the refresh is sent");
                if let Some(AppEvent::Data(DataEvent::Refreshed { book, .. })) = event
                    && matches!(*book, DataEvent::Orders(_))
                {
                    return;
                }
            }
        };

        for _ in 0..3 {
            app.on_ws(TickerEvent::OrderUpdate(Box::new(sample_order("OPEN"))));
        }
        wait_for_orders().await;
        app.on_event(AppEvent::Timer);
        assert!(app.postback_refresh_due, "the burst waits for its turn");

        app.last_postback_refresh = Instant::now().checked_sub(Duration::from_secs(2));
        app.on_event(AppEvent::Timer);
        wait_for_orders().await;
        assert!(!app.postback_refresh_due);
        app.last_postback_refresh = None;
        app.on_event(AppEvent::Timer);
        orders.assert_calls_async(2).await;
    }

    #[test]
    fn live_volume_keeps_the_history_count_and_adds_observed_trades() {
        use crate::tui::app::test_support::{ltp_tick, master_inst};
        use crate::tui::candles::SeriesKey;
        use crate::tui::data::{ChartInterval, test_models::candle_at};
        use crate::tui::instruments::InstrumentStore;
        use std::sync::Arc;

        const INFY: u32 = 408_065;
        let mut app = test_app();
        app.instruments = Some(Arc::new(InstrumentStore::new(vec![master_inst(
            "NSE", "NSE", "INFY", INFY,
        )])));
        let five = SeriesKey::new(INFY, ChartInterval::M5);
        let day = SeriesKey::new(INFY, ChartInterval::Day);
        let five_bar = candle_at("2026-07-22 10:00:00", 100.0, 100.0, 100.0, 100.0, 120);
        let time = u32::try_from(five_bar.date.timestamp()).unwrap();
        app.candles.insert(five, vec![five_bar]);
        app.candles.insert(
            day,
            vec![candle_at("2026-07-22", 100.0, 100.0, 100.0, 100.0, 4_800)],
        );
        // A price-only packet must not use cumulative volume cached before
        // the historical candles were loaded.
        let mut cached = ltp_tick(INFY, 100.0);
        cached.volume = Some(4_000);
        app.ticks.insert(INFY, cached);

        // The daily candle takes the day's total. The other counts from the first.
        for (index, (volume, traded, day_volume)) in [
            (None, 0, 4_800),
            (Some(0), 0, 4_800),
            (Some(5_000), 0, 5_000),
            (Some(5_040), 40, 5_040),
            (Some(5_040), 40, 5_040),
            (Some(0), 40, 5_040),
            (Some(5_030), 40, 5_040),
            (None, 40, 5_040),
            (Some(5_070), 70, 5_070),
        ]
        .into_iter()
        .enumerate()
        {
            let mut tick = ltp_tick(INFY, 101.0);
            tick.last_trade_time = Some(time + u32::try_from(index).unwrap() + 1);
            tick.volume = volume;
            app.on_ws(TickerEvent::Ticks(vec![tick]));
            assert_eq!(app.candles.candles(five).unwrap()[0].volume, 120 + traded);
            assert_eq!(app.candles.candles(day).unwrap()[0].volume, day_volume);
            assert_eq!(
                app.candles.candles(five).unwrap()[0].close.to_bits(),
                101.0_f64.to_bits()
            );
        }

        app.on_ws(TickerEvent::Connected);
        let mut tick = ltp_tick(INFY, 101.0);
        tick.last_trade_time = Some(time + 60);
        tick.volume = Some(8_000);
        app.on_ws(TickerEvent::Ticks(vec![tick]));
        assert_eq!(
            app.candles.candles(five).unwrap()[0].volume,
            190,
            "a connection gap may span several candles"
        );
        assert_eq!(app.candles.candles(day).unwrap()[0].volume, 8_000);
    }

    #[tokio::test]
    async fn polled_prices_replace_the_last_tick_until_the_ticker_sends_a_new_one() {
        use crate::tui::app::test_support::{ltp_tick, position};
        use crate::tui::data::{DataEvent, position_live_pnl, test_models};

        const TOKEN: u32 = 1;
        fn poll_asked_at(app: &mut App, asked_at: Instant, last: f64) -> (f64, f64) {
            let pnl = (last - 100.0) * -10.0;
            let mut positions = test_models::positions();
            positions.net = vec![position("INFY", TOKEN, -10, pnl, last, 100.0)];
            app.on_data(DataEvent::PolledPrices {
                asked_at,
                prices: vec![(TOKEN, last)],
            });
            app.on_data(DataEvent::Positions(Ok(positions)));
            let row = &app.positions.as_ref().unwrap().net[0];
            let ltp = app.live_ltp(TOKEN);
            (ltp.unwrap(), position_live_pnl(row, ltp))
        }
        fn poll(app: &mut App, last: f64) -> (f64, f64) {
            poll_asked_at(app, Instant::now(), last)
        }
        // Two calls to the Windows clock in a row can give the same time.
        fn just_now() -> Instant {
            let now = Instant::now();
            std::thread::sleep(Duration::from_millis(2));
            now
        }
        let reconnecting = || TickerEvent::Reconnecting {
            attempt: 1,
            delay: Duration::from_secs(1),
            reason: "connection lost".into(),
        };

        let mut app = test_app();
        app.on_ws(TickerEvent::Connected);
        let mut tick = ltp_tick(TOKEN, 90.0);
        (tick.low, tick.high, tick.close) = (Some(89.0), Some(110.0), Some(100.0));
        tick.last_trade_time = Some(1_757_500_000);
        tick.depth = Some(kiteconnect::ticker::MarketDepth::default());
        let before_the_tick = just_now();
        app.on_ws(TickerEvent::Ticks(vec![tick]));
        assert_eq!(poll(&mut app, 95.0), (90.0, 100.0), "the tick is newer");

        app.on_ws(reconnecting());
        assert_eq!(
            poll_asked_at(&mut app, before_the_tick, 110.0),
            (90.0, 100.0),
            "a slow answer from before the tick"
        );
        assert_eq!(poll(&mut app, 0.0).0, 90.0, "Kite sent no price");
        assert_eq!(poll(&mut app, 90.0), (90.0, 100.0));
        assert!(app.tick(TOKEN).unwrap().depth.is_some());

        let asked_between_attempts = Instant::now();
        app.on_ws(reconnecting());
        assert_eq!(
            poll_asked_at(&mut app, asked_between_attempts, 120.0),
            (120.0, -200.0)
        );
        let tick = app.tick(TOKEN).unwrap();
        assert_eq!(
            (tick.low, tick.high, tick.close),
            (Some(89.0), Some(120.0), Some(100.0)),
            "the day's range covers the new price"
        );
        assert!(tick.depth.is_none() && tick.last_trade_time.is_none());

        let asked_first = just_now();
        assert_eq!(poll(&mut app, 120.0), (120.0, -200.0));
        app.on_data(DataEvent::PolledPrices {
            asked_at: asked_first,
            prices: vec![(TOKEN, 80.0)],
        });
        assert_eq!(app.live_ltp(TOKEN), Some(120.0), "a slower, older book");

        app.on_ws(TickerEvent::Connected);
        assert_eq!(poll(&mut app, 122.0), (122.0, -220.0), "no new tick yet");
        app.on_ws(TickerEvent::Ticks(vec![ltp_tick(TOKEN, 123.0)]));
        assert_eq!(poll(&mut app, 122.0), (123.0, -230.0));
    }

    #[test]
    fn a_non_auth_fatal_close_refuses_trading_with_its_actual_reason() {
        let mut app = test_app();
        app.on_ws(TickerEvent::Closed(CloseReason::HandshakeRejected(
            "unsupported ticker protocol".to_string(),
        )));
        assert_eq!(app.ws_fatal.as_deref(), Some("unsupported ticker protocol"));
        assert!(app.trading_disabled());
        assert_eq!(
            app.toasts().back().unwrap().text,
            "unsupported ticker protocol"
        );
    }

    #[test]
    fn an_auth_fatal_close_keeps_the_auth_expired_refusal() {
        let mut app = test_app();
        app.on_ws(TickerEvent::Closed(CloseReason::AuthRejected(
            "TokenException".to_string(),
        )));
        assert!(app.trading_disabled());
        assert_eq!(
            app.toasts().back().unwrap().text,
            "auth expired, run `kite auth login`"
        );
    }
}
