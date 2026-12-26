use super::super::charts::{candle_bucket, candle_tick_epoch, now_epoch};
use super::super::{App, FLASH_TTL, ToastLevel};
use crate::tui::data;
use crate::tui::event::WsState;
use crate::tui::format;
use crate::tui::ticks;
use kiteconnect::ticker::{CloseReason, Tick, TickerEvent};
use std::collections::hash_map::Entry;
use std::time::{Duration, Instant};

impl App {
    pub(in crate::tui::app) fn on_ws(&mut self, event: TickerEvent) {
        match event {
            TickerEvent::Ticks(ticks) => {
                for tick in ticks {
                    self.on_tick(tick);
                }
            }
            TickerEvent::Connected => {
                if self.ws_state == WsState::Reconnecting {
                    self.refetch_charts();
                }
                self.ws_state = WsState::Connected;
                self.candles.forget_volume_totals();
                // Keep the display cache, but require a price from this connection for GTTs.
                self.stale_ltps = self.ticks.keys().copied().collect();
                self.circuit_failures = 0;
                self.ensure_circuits();
            }
            TickerEvent::Reconnecting { reason, .. } => {
                self.ws_state = WsState::Reconnecting;
                self.toast_error(reason);
            }
            TickerEvent::OrderUpdate(value) => {
                self.toast(
                    ToastLevel::Info,
                    format!("order update: {} {}", value.tradingsymbol, value.status),
                );

                let now = Instant::now();
                let recent = self
                    .last_postback_refresh
                    .is_some_and(|at| now.duration_since(at) < Duration::from_secs(2));
                if !recent {
                    self.last_postback_refresh = Some(now);
                    data::spawn_refresh_orders(self.client.clone(), self.events_tx.clone());
                    data::spawn_refresh_positions(self.client.clone(), self.events_tx.clone());
                }
            }
            TickerEvent::InvalidOrderUpdate { error, .. } => {
                self.toast_error(format!("order update could not be decoded: {error}"));
            }
            TickerEvent::Closed(reason) => {
                self.ws_state = WsState::Closed;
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
        let wall_epoch = now_epoch();
        let tick_epoch = candle_tick_epoch(&tick, wall_epoch);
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

        if let Some(price) = last_price
            && let Some(exchange) = exchange
            && format::exchange_session_open(exchange, tick_epoch)
        {
            self.candles
                .fold_tick(token, price, vol_cum, |interval, last_epoch| {
                    candle_bucket(last_epoch, tick_epoch, interval, exchange)
                });
        }
    }

    pub(in crate::tui::app) fn sample_prices(&mut self, epoch: u64) {
        let connected = self.ws_state == WsState::Connected;
        self.price_trails.sample(epoch, &self.ticks, |token| {
            connected
                && !self.stale_ltps.contains(&token)
                && self
                    .instruments
                    .as_ref()
                    .and_then(|store| store.by_token(token))
                    .is_some_and(|instrument| {
                        format::exchange_session_open(&instrument.exchange, epoch)
                    })
        });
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
