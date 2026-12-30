use super::panes::holdings::holding_identity;
use super::panes::orders::order_identity;
use super::panes::positions::position_identity;
use super::{App, ChartTarget, PaneId};
use crate::tui::candles::{CandleStore, Roll, SeriesKey};
use crate::tui::data::{self, Candle, ChartInterval};
use crate::tui::format;
use crate::tui::pane_state::{ChartBinding, ChartPane};
use kiteconnect::ticker::Tick;
use std::time::SystemTime;

/// How many option legs keep their candles, so stepping back and forth between
/// a few strikes does not fetch them again.
pub(in crate::tui::app) const RECENT_LEGS: usize = 8;

impl App {
    pub(in crate::tui::app) fn resolve_chart_binding(
        &self,
        binding: ChartBinding,
    ) -> Option<ChartTarget> {
        match binding {
            ChartBinding::Instrument(token) => {
                let instrument = self.instruments.as_ref()?.by_token(token)?;
                Some(ChartTarget {
                    exchange: instrument.exchange.clone(),
                    tradingsymbol: instrument.tradingsymbol.clone(),
                    instrument_token: token,
                    row_identity: format!("instrument:{token}"),
                })
            }
            ChartBinding::UnderlyingOf(pane) => {
                let chain = self.chain_pane_of(pane)?;
                let token = chain.spot_token()?;
                let underlying = chain.underlying();
                Some(ChartTarget {
                    exchange: self
                        .instruments
                        .as_ref()
                        .and_then(|store| store.by_token(token))
                        .map_or_else(|| "NSE".to_string(), |inst| inst.exchange.clone()),
                    tradingsymbol: underlying.to_string(),
                    instrument_token: token,
                    row_identity: format!("underlying:{underlying}"),
                })
            }
            ChartBinding::SelectionOf(pane) => match pane {
                PaneId::TradingWatch => {
                    self.watch_instance(pane)?
                        .selected(&self.watch)
                        .map(|item| ChartTarget {
                            exchange: item.exchange.clone(),
                            tradingsymbol: item.tradingsymbol.clone(),
                            instrument_token: item.instrument_token,
                            row_identity: format!("watch:{}", item.instrument_token),
                        })
                }
                PaneId::PortfolioPositions => {
                    self.selected_position_in(pane).map(|position| ChartTarget {
                        exchange: position.exchange.clone(),
                        tradingsymbol: position.tradingsymbol.clone(),
                        instrument_token: position.instrument_token,
                        row_identity: position_identity(position),
                    })
                }
                PaneId::OrdersBook | PaneId::TradingOrders => {
                    self.selected_order_in(pane).map(|order| ChartTarget {
                        exchange: order.exchange.clone(),
                        tradingsymbol: order.tradingsymbol.clone(),
                        instrument_token: order.instrument_token,
                        row_identity: order_identity(order),
                    })
                }
                PaneId::PortfolioHoldings => {
                    self.selected_holding_in(pane).map(|holding| ChartTarget {
                        exchange: holding.exchange.clone(),
                        tradingsymbol: holding.tradingsymbol.clone(),
                        instrument_token: holding.instrument_token,
                        row_identity: holding_identity(holding),
                    })
                }
                PaneId::DerivativesChain => {
                    let chain = self.chain_pane_of(pane)?;
                    // The first spot price moves this selection to the ATM strike.
                    if chain.awaits_spot() {
                        return None;
                    }
                    let leg = chain.focused_leg()?.ok()?;
                    Some(ChartTarget {
                        row_identity: format!("leg:{}", leg.instrument_token),
                        exchange: leg.exchange,
                        tradingsymbol: leg.tradingsymbol,
                        instrument_token: leg.instrument_token,
                    })
                }

                _ => None,
            },
        }
    }

    #[cfg(test)]
    pub fn want_candles_for_test(&mut self, key: SeriesKey) {
        self.candle_requests.want(key, false);
    }

    pub(in crate::tui::app) fn refresh_linked_charts(&mut self) {
        for pane in PaneId::CHARTS {
            let Some(binding) = self.chart_of(pane).map(ChartPane::binding) else {
                continue;
            };
            let resolved = self.resolve_chart_binding(binding);
            if let Some(chart) = self.chart_instance_mut(pane) {
                chart.resolve(resolved);
            }
        }
    }

    pub(in crate::tui::app) fn publish_chart_target(&mut self) {
        let resolved = self.resolve_chart_binding(self.chart_pane.binding());
        self.chart_pane.resolve(resolved);
    }

    pub(in crate::tui::app) fn ensure_candles(&mut self, immediate: bool) {
        self.refresh_linked_charts();
        let wanted = self.demanded_series();
        self.candle_requests.retain(|key| wanted.contains(&key));
        let missing = wanted
            .into_iter()
            .filter(|key| !self.candles.contains(*key));
        self.candle_requests.want_all(missing, immediate);
        if let Some(key) = self.derivatives_leg.key()
            && self.candles.contains(key)
        {
            self.remember_leg(key);
        }
        self.pump_candles();
    }

    pub(in crate::tui::app) fn store_candles(&mut self, key: SeriesKey, candles: Vec<Candle>) {
        self.candles.insert(key, candles);
        if self.derivatives_chain.has_leg(key.token) {
            self.remember_leg(key);
        }
    }

    /// Marks a loaded leg as the most recent and drops the one that falls off
    /// the end. Every leg of the chain is subscribed, so the subscription
    /// pruning alone would keep each one that was ever charted.
    fn remember_leg(&mut self, key: SeriesKey) {
        if self.recent_legs.last() == Some(&key) {
            return;
        }
        self.recent_legs
            .retain(|recent| *recent != key && self.candles.contains(*recent));
        self.recent_legs.push(key);
        if self.recent_legs.len() > RECENT_LEGS {
            let oldest = self.recent_legs.remove(0);
            if !self.demanded_series().contains(&oldest) {
                self.candles.retain(|kept| kept != oldest);
            }
        }
    }

    /// Drops every chart's candles, which miss the ticks of a connection gap, and
    /// asks again for the charts on screen.
    pub(in crate::tui::app) fn refetch_charts(&mut self) {
        self.recent_legs.clear();
        self.candles.retain(|_| false);
        self.ensure_candles(false);
    }

    fn prune_candle_requests(&mut self) {
        let wanted = self.demanded_series();
        self.candle_requests.retain(|key| wanted.contains(&key));
    }

    fn demanded_series(&self) -> Vec<SeriesKey> {
        let mut keys: Vec<SeriesKey> = Vec::new();
        let mut want = |key: Option<SeriesKey>| {
            if let Some(key) = key
                && !keys.contains(&key)
            {
                keys.push(key);
            }
        };
        want(self.open_chart().and_then(ChartPane::key));
        for pane in self.workspaces.panes(self.workspace).iter().copied() {
            // The leg changes with every strike, so a hidden one must not
            // spend historical requests.
            if pane == PaneId::DerivativesLeg && !self.pane_is_visible(pane) {
                continue;
            }
            if pane.is_chart() {
                want(self.chart_of(pane).and_then(ChartPane::key));
            }
        }
        keys
    }

    pub(in crate::tui::app) fn pump_candles(&mut self) {
        if let Some(key) = self.candle_requests.take_next() {
            self.spawn_candles(key);
        }
    }

    fn spawn_candles(&mut self, key: SeriesKey) {
        data::spawn_fetch_candles(
            self.client.clone(),
            self.events_tx.clone(),
            key.token,
            key.interval,
        );
    }

    pub(in crate::tui::app) fn tick_candles(&mut self) {
        // A resize can reveal or hide the leg chart without any key press.
        let visible = self.pane_is_visible(PaneId::DerivativesLeg);
        if visible == self.leg_visible {
            self.prune_candle_requests();
            self.pump_candles();
        } else {
            self.leg_visible = visible;
            self.ensure_candles(false);
        }
    }

    pub fn candle_store(&self) -> &CandleStore {
        &self.candles
    }

    pub fn candles_loading(&self, key: SeriesKey) -> bool {
        self.candle_requests.is_loading(key)
    }
}

pub(in crate::tui::app) fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn interval_secs(interval: ChartInterval) -> u64 {
    match interval {
        ChartInterval::M1 => 60,
        ChartInterval::M5 => 300,
        ChartInterval::M15 => 900,
        ChartInterval::H1 => 3_600,
        ChartInterval::Day => 86_400,
    }
}

/// When the tick's price was made, if its packet says so. Only full packets do.
pub(in crate::tui::app) fn tick_event_epoch(tick: &Tick) -> Option<u64> {
    let event_time = if tick.is_index {
        tick.exchange_time.or(tick.last_trade_time)
    } else {
        tick.last_trade_time.or(tick.exchange_time)
    };
    event_time.map(u64::from)
}

/// Whether a price without a time was made in a session. It counts as made `now`.
/// At a weekend something must have traded that day, `last_trade` on the exchange,
/// as Kite sends the last price again to every new subscriber.
pub(in crate::tui::app) fn in_session_now(
    exchange: &str,
    now: u64,
    last_trade: Option<u64>,
) -> bool {
    format::exchange_session_open(exchange, now)
        || format::exchange_hours_contain(exchange, now)
            && last_trade.is_some_and(|trade| format::date_ist(trade) == format::date_ist(now))
}

/// Intraday candles count from the exchange's open, as Kite's do: 60-minute
/// candles on NSE start at 09:15, 10:15 and so on. Daily candles start at
/// midnight IST.
pub(in crate::tui::app) fn candle_bucket(
    last_epoch: i64,
    tick_epoch: u64,
    interval: ChartInterval,
    exchange: &str,
) -> Roll {
    let step = interval_secs(interval);
    let from_open = if interval == ChartInterval::Day {
        0
    } else {
        format::exchange_open(exchange).map_or(0, |open| open % step)
    };
    // Added to an epoch, this puts every candle start on a multiple of `step`.
    let shift = 19_800 - from_open;
    let tick_bucket = (tick_epoch + shift) / step;
    let last_bucket = (last_epoch + i64::try_from(shift).expect("bucket shift fits i64"))
        .div_euclid(i64::try_from(step).expect("chart interval fits i64"));
    match (i64::try_from(tick_bucket).expect("chart interval bucket fits i64")).cmp(&last_bucket) {
        std::cmp::Ordering::Less => Roll::Skip,
        std::cmp::Ordering::Equal => Roll::Extend,
        std::cmp::Ordering::Greater => Roll::Open(tick_bucket * step - shift),
    }
}

#[cfg(test)]
mod tests {
    use super::super::Preset;
    use super::super::test_support::{char_key, sample_order, test_app};
    use crate::tui::candles::SeriesKey;
    use crate::tui::data::{ChartInterval, DataEvent};
    use crate::tui::workspace::PaneId;

    #[tokio::test]
    async fn a_hidden_inline_chart_demands_no_candles() {
        let mut app = test_app();
        let mut order = sample_order("COMPLETE");
        order.tradingsymbol = "TCS".into();
        order.instrument_token = 2_953_217;
        app.orders = Some(vec![order.clone()]);
        app.show_pane(PaneId::OrdersBook);
        app.on_key(char_key('c'));
        let key = SeriesKey::new(2_953_217, app.chart_pane.interval());
        assert_eq!(app.candle_requests.inflight(), Some(key), "c fetches");

        app.switch_workspace(Preset::Trading);
        app.on_data(DataEvent::Candles {
            token: key.token,
            interval: key.interval,
            result: Ok(Vec::new()),
        });
        app.on_data(DataEvent::Orders(Ok(vec![order])));
        assert_eq!(app.candle_requests.inflight(), None);
        assert!(
            !app.candle_requests.queued().contains(&key),
            "the Orders poll re-queued a chart that is not on screen"
        );
    }

    #[test]
    fn candle_bucket_classifies_earlier_current_and_later_ticks() {
        use super::{Roll, candle_bucket};

        let bucket_start = 1_704_080_700u64;
        let last_epoch = 1_704_080_700;
        assert_eq!(
            candle_bucket(last_epoch, bucket_start - 60, ChartInterval::M1, "NSE"),
            Roll::Skip
        );
        assert_eq!(
            candle_bucket(last_epoch, bucket_start + 30, ChartInterval::M1, "NSE"),
            Roll::Extend
        );
        assert_eq!(
            candle_bucket(last_epoch, bucket_start + 60, ChartInterval::M1, "NSE"),
            Roll::Open(1_704_080_760)
        );
        assert_eq!(
            candle_bucket(last_epoch, bucket_start + 60, ChartInterval::M5, "NSE"),
            Roll::Extend
        );
        assert_eq!(
            candle_bucket(last_epoch, bucket_start + 300, ChartInterval::M5, "NSE"),
            Roll::Open(1_704_081_000)
        );
    }

    #[test]
    fn candle_bucket_day_interval_rejects_prior_days() {
        use super::{Roll, candle_bucket};
        let last_epoch = 1_704_080_700;
        let same_day = 1_704_080_700u64;
        assert_eq!(
            candle_bucket(last_epoch, same_day - 86_400, ChartInterval::Day, "NSE"),
            Roll::Skip
        );
        assert_eq!(
            candle_bucket(last_epoch, same_day, ChartInterval::Day, "NSE"),
            Roll::Extend
        );
        assert!(matches!(
            candle_bucket(last_epoch, same_day + 86_400, ChartInterval::Day, "NSE"),
            Roll::Open(_)
        ));
    }

    #[test]
    fn candle_bucket_counts_hours_from_the_exchange_open() {
        use super::{Roll, candle_bucket};
        // 2024-01-01 in IST: 10:15 opens an NSE hour, 10:00 an MCX hour.
        let nse_last = 1_704_084_300;
        assert_eq!(
            candle_bucket(nse_last, 1_704_084_299, ChartInterval::H1, "NSE"),
            Roll::Skip,
            "10:14:59 belongs to the 09:15 candle"
        );
        assert_eq!(
            candle_bucket(nse_last, 1_704_087_000, ChartInterval::H1, "NSE"),
            Roll::Extend,
            "11:00 is inside the 10:15 candle"
        );
        assert_eq!(
            candle_bucket(nse_last, 1_704_087_899, ChartInterval::H1, "NSE"),
            Roll::Extend
        );
        assert_eq!(
            candle_bucket(nse_last, 1_704_087_900, ChartInterval::H1, "NSE"),
            Roll::Open(1_704_087_900),
            "11:15 opens the next one"
        );
        assert_eq!(
            candle_bucket(nse_last, 1_704_087_900, ChartInterval::H1, "NFO"),
            Roll::Open(1_704_087_900)
        );

        let mcx_last = 1_704_083_400;
        assert_eq!(
            candle_bucket(mcx_last, 1_704_086_999, ChartInterval::H1, "MCX"),
            Roll::Extend
        );
        assert_eq!(
            candle_bucket(mcx_last, 1_704_087_000, ChartInterval::H1, "MCX"),
            Roll::Open(1_704_087_000),
            "MCX opens at 09:00, so its hours start on the hour"
        );

        assert_eq!(
            candle_bucket(1_704_080_700, 1_704_167_100, ChartInterval::Day, "NSE"),
            Roll::Open(1_704_133_800),
            "a day still starts at midnight"
        );
    }

    #[test]
    fn candle_tick_time_uses_trade_time_for_scrips_and_exchange_time_for_indices() {
        use super::tick_event_epoch;
        use kiteconnect::ticker::Tick;

        let mut regular = Tick::default();
        regular.last_trade_time = Some(100);
        regular.exchange_time = Some(200);
        assert_eq!(tick_event_epoch(&regular), Some(100));

        let mut index = Tick::default();
        index.is_index = true;
        index.last_trade_time = Some(100);
        index.exchange_time = Some(200);
        assert_eq!(tick_event_epoch(&index), Some(200));
        assert_eq!(tick_event_epoch(&Tick::default()), None);
    }

    #[test]
    fn a_price_without_a_time_counts_at_a_weekend_once_the_exchange_trades() {
        use super::in_session_now;
        const FRIDAY_1100: u64 = 1_783_661_400;
        const SATURDAY_1100: u64 = FRIDAY_1100 + 86_400;
        const EVENING: u64 = 9 * 3_600;

        for (now, last_trade, open) in [
            (FRIDAY_1100, None, true),
            (FRIDAY_1100 + EVENING, None, false),
            (SATURDAY_1100, None, false),
            (SATURDAY_1100, Some(FRIDAY_1100), false),
            (SATURDAY_1100, Some(SATURDAY_1100 - 60), true),
            (SATURDAY_1100 + EVENING, Some(SATURDAY_1100), false),
            (SATURDAY_1100 + 86_400, Some(SATURDAY_1100), false),
        ] {
            assert_eq!(
                in_session_now("NSE", now, last_trade),
                open,
                "{now} {last_trade:?}"
            );
        }
    }
}
