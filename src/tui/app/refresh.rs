//! One account snapshot per resource per session. Rendering records demand,
//! while the event loop owns all scheduling and network dispatch.
use super::{App, charts::now_epoch};
use crate::tui::{
    bids,
    data::{self, DataEvent},
    format,
    settings::PollIntervals,
    workspace::{Band, PaneId, Resolved},
};
use std::cell::Cell;
use std::time::{Duration, Instant};

const IDLE: Duration = Duration::from_secs(300);
const COALESCE: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Resource {
    Orders,
    Positions,
    Holdings,
    Mf,
    Margins,
    Auctions,
    Gtt,
    Alerts,
}
use Resource::{Alerts, Auctions, Gtt, Holdings, Margins, Mf, Orders, Positions};
const ALL: [Resource; 8] = [
    Orders, Positions, Holdings, Mf, Margins, Auctions, Gtt, Alerts,
];

#[derive(Default)]
struct Snapshot {
    fetched: Option<Instant>,
    inflight: bool,
    dirty: bool,
    failures: u8,
    due: Option<Instant>,
}

impl Snapshot {
    fn invalidate(&mut self, when: Instant) {
        // Keep the first deadline so a continuous stream cannot starve the fetch.
        if !self.dirty || self.failures > 0 {
            self.due = Some(when);
        }
        self.dirty = true;
        self.failures = 0;
    }

    fn ready(&self, now: Instant) -> bool {
        !self.inflight
            && (self.dirty || self.fetched.is_none())
            && self.failures <= 2
            && self.due.is_none_or(|at| now >= at)
    }

    fn begin(&mut self) {
        self.inflight = true;
        self.dirty = false;
        self.due = None;
    }

    // Invalidations received after dispatch require one trailing fetch.
    fn complete(&mut self, now: Instant, success: bool) -> bool {
        let superseded = self.inflight && self.dirty;
        self.inflight = false;
        if superseded {
            return false;
        }
        if success {
            self.dirty = false;
            self.fetched = Some(now);
            self.failures = 0;
        } else {
            self.dirty = true;
            self.failures = self.failures.saturating_add(1);
            self.due = Some(now + Duration::from_secs(if self.failures == 1 { 2 } else { 10 }));
        }
        true
    }
}

type Demand = [bool; ALL.len()];

pub(super) struct Refresh {
    slots: [Snapshot; ALL.len()],
    visible: Cell<Demand>,
    previous: Demand,
    intervals: PollIntervals,
    last_input: Instant,
    wake: bool,
    start: bool,
}

impl Refresh {
    pub(super) fn new(intervals: PollIntervals) -> Self {
        Self {
            slots: Default::default(),
            visible: Cell::default(),
            previous: Default::default(),
            intervals,
            last_input: Instant::now(),
            wake: false,
            start: true,
        }
    }

    pub(super) fn input(&mut self, now: Instant) {
        self.wake |= now.duration_since(self.last_input) >= IDLE;
        self.last_input = now;
    }

    pub(super) fn workspace_changed(&mut self) {
        // The dashboard and the dedicated books can share a snapshot.
        // Recheck its age even if the resource stays visible across the switch.
        self.previous.fill(false);
    }

    pub(super) fn activate(&mut self, resource: Resource) {
        self.previous[resource as usize] = false;
    }

    fn age_limit(&self, resource: Resource) -> Duration {
        let i = self.intervals;
        match resource {
            Orders => i.orders,
            Positions => i.positions,
            Holdings | Auctions | Mf => i.holdings,
            Margins => i.margins,
            Gtt => i.gtt,
            Alerts => i.alerts,
        }
    }

    fn alert_interval(&self, now: Instant, open: bool) -> Duration {
        let mut interval = self.intervals.alerts;
        if now.duration_since(self.last_input) >= IDLE {
            interval = (interval * 6).min(Duration::from_secs(crate::tui::settings::MAX_POLL));
        }
        if !open {
            interval = interval.max(IDLE);
        }
        interval
    }

    fn due(&mut self, now: Instant, alert_market_open: impl Fn() -> bool) -> Demand {
        let mut due = [false; ALL.len()];
        let visible = self.visible.get();
        for resource in ALL {
            let i = resource as usize;
            let initial = self.start && matches!(resource, Holdings | Mf);
            if !visible[i] && !initial {
                continue;
            }
            let age = self.slots[i].fetched.map(|at| now.duration_since(at));
            let activate = self.wake || !self.previous[i];
            let revalidate = activate
                && !matches!(resource, Holdings | Mf)
                && age.is_some_and(|elapsed| elapsed >= self.age_limit(resource));
            // Alert trigger counts drive notifications even outside the Alerts pane.
            let periodic = resource == Alerts
                && !self.slots[i].inflight
                && age.is_some_and(|elapsed| {
                    elapsed >= self.alert_interval(now, false)
                        || (elapsed >= self.alert_interval(now, true) && alert_market_open())
                });
            let slot = &mut self.slots[i];
            if !slot.inflight
                && ((!slot.dirty && (revalidate || periodic)) || (activate && slot.failures > 2))
            {
                slot.invalidate(now);
            }
            // A long outage must not permanently silence trigger notifications.
            if resource == Alerts
                && slot.failures > 2
                && slot.due.is_some_and(|at| now >= at + IDLE)
            {
                slot.invalidate(now);
            }
            due[i] = slot.ready(now);
        }
        self.start = false;
        self.wake = false;
        self.previous = visible;
        due
    }
}

impl App {
    pub(in crate::tui) fn record_account_demand(&self, layout: &Resolved) {
        let mut wanted = [false; ALL.len()];
        let mut want = |resource: Resource| wanted[resource as usize] = true;
        want(Margins); // header
        want(Alerts); // notifications and watchlist markers
        if layout.band(Band::Account).is_some() {
            want(Orders);
            want(Gtt);
            want(Positions);
            want(Holdings);
        }
        if layout.band(Band::Kpi).is_some() {
            want(Positions);
            want(Holdings);
        }
        for pane in layout.panes() {
            match pane.id {
                PaneId::OverviewPositions
                | PaneId::PortfolioPositions
                | PaneId::DerivativesChain => want(Positions),
                PaneId::OverviewHoldings | PaneId::PortfolioHoldings => want(Holdings),
                PaneId::TradingOrders | PaneId::OrdersBook => want(Orders),
                PaneId::PortfolioMf => want(Mf),
                PaneId::OrdersGtt => want(Gtt),
                PaneId::InvestBids if self.bids_pane.section() == bids::Section::Auctions => {
                    want(Auctions);
                }
                _ => {}
            }
        }
        self.refresh.visible.set(wanted);
    }

    pub(in crate::tui) fn stale_account(&self) -> Option<&'static str> {
        let visible = self.refresh.visible.get();
        ALL.into_iter()
            .find(|&r| visible[r as usize] && self.refresh.slots[r as usize].failures > 0)
            .map(|r| match r {
                Orders => "orders stale",
                Positions => "positions stale",
                Holdings => "holdings stale",
                Mf => "MF stale",
                Margins => "funds stale",
                Auctions => "auctions stale",
                Gtt => "GTT stale",
                Alerts => "alerts stale",
            })
    }

    pub(in crate::tui) fn refresh_accounts(&mut self) {
        self.refresh_at(Instant::now(), now_epoch());
    }

    fn refresh_at(&mut self, now: Instant, epoch: u64) {
        let alerts = self.alerts.as_deref().unwrap_or_default();
        let open = || {
            alerts.iter().any(|a| {
                data::alert_is_enabled(a)
                    && (format::exchange_session_open(&a.lhs_exchange, epoch)
                        || a.rhs_exchange
                            .as_ref()
                            .is_some_and(|ex| format::exchange_session_open(ex, epoch)))
            })
        };
        let due = self.refresh.due(now, open);
        for r in ALL {
            if due[r as usize] {
                self.request_snapshot(r);
            }
        }
    }

    pub(super) fn invalidate_accounts(&mut self) {
        for slot in &mut self.refresh.slots {
            slot.invalidate(Instant::now());
        }
    }

    pub(super) fn order_changed(&mut self, execution: bool) {
        let at = Instant::now() + COALESCE;
        for r in [Orders, Positions, Margins, Gtt] {
            self.refresh.slots[r as usize].invalidate(at);
        }
        if execution {
            for r in [Holdings, Auctions] {
                self.refresh.slots[r as usize].invalidate(at);
            }
        }
    }

    pub(super) fn request_snapshot(&mut self, resource: Resource) {
        let slot = &mut self.refresh.slots[resource as usize];
        if slot.inflight {
            return;
        }
        slot.begin();
        let client = self.client.clone();
        let tx = self.events_tx.clone();
        match resource {
            Orders => {
                data::spawn_refresh_orders(client, tx);
            }
            Positions => {
                data::spawn_refresh_positions(client, tx);
            }
            Holdings => {
                data::spawn_refresh_holdings(client, tx);
            }
            Mf => data::spawn_refresh_mf_holdings(client, tx),
            Auctions => {
                data::spawn_refresh_auctions(client, tx);
            }
            Gtt => data::spawn_refresh_gtts(client, tx),
            Margins => {
                data::spawn_refresh_margins(client, tx);
            }
            Alerts => {
                data::spawn_refresh_alerts(client, tx, self.alert_fetch_requests.clone());
            }
        }
    }

    pub(super) fn changed(&mut self, resource: Resource) {
        self.refresh.slots[resource as usize].invalidate(Instant::now());
    }

    pub(super) fn accept_snapshot(&mut self, event: &DataEvent) -> bool {
        let (r, ok) = match event {
            DataEvent::Orders(v) => (Orders, v.is_ok()),
            DataEvent::Positions(v) => (Positions, v.is_ok()),
            DataEvent::Holdings(v) => (Holdings, v.is_ok()),
            DataEvent::MfHoldings(v) => (Mf, v.is_ok()),
            DataEvent::Auctions(v) => (Auctions, v.is_ok()),
            DataEvent::Margins(v) => (Margins, v.is_ok()),
            DataEvent::Gtts(v) => (Gtt, v.is_ok()),
            DataEvent::Alerts { result, .. } => (Alerts, result.is_ok()),
            _ => return true,
        };
        self.refresh.slots[r as usize].complete(Instant::now(), ok)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::test_support::{
        ltp_tick, mock_app, render, sample_order, server_alert, test_app,
    };
    use crate::tui::event::AppEvent;
    use crate::tui::workspace::Preset;
    use kiteconnect::TickerEvent;

    fn loaded(now: Instant) -> Refresh {
        let mut state = Refresh::new(crate::tui::settings::Settings::default().poll_intervals());
        state.last_input = now;
        state.visible.set([true; ALL.len()]);
        assert_eq!(state.due(now, || false), [true; ALL.len()]);
        for slot in &mut state.slots {
            slot.begin();
            assert!(slot.complete(now, true));
        }
        state
    }

    #[test]
    fn idle_slows_alerts_and_the_first_input_refreshes_once() {
        let start = Instant::now();
        let mut state = loaded(start);
        assert_eq!(state.alert_interval(start, true), Duration::from_secs(60));
        assert_eq!(state.alert_interval(start, false), IDLE);
        let now = start + IDLE;
        assert_eq!(state.alert_interval(now, true), Duration::from_secs(360));
        assert!(!state.due(now, || true).contains(&true));
        state.input(now);
        let due = state.due(now, || true);
        for r in ALL {
            assert_eq!(due[r as usize], !matches!(r, Holdings | Mf));
        }
        for slot in &mut state.slots {
            slot.begin();
            slot.complete(now, true);
        }
        state.input(now);
        assert!(!state.due(now, || true).contains(&true));
        state.intervals.alerts = Duration::from_secs(120);
        assert_eq!(
            state.alert_interval(now + IDLE, true),
            Duration::from_secs(600)
        );
    }

    #[tokio::test]
    async fn closed_hour_does_not_poll_orders_or_positions() {
        let server = httpmock::MockServer::start_async().await;
        let orders = server
            .mock_async(|when, then| {
                when.path("/orders");
                then.status(200).body(r#"{"status":"success","data":[]}"#);
            })
            .await;
        let positions = server
            .mock_async(|when, then| {
                when.path("/portfolio/positions");
                then.status(200)
                    .body(r#"{"status":"success","data":{"net":[],"day":[]}}"#);
            })
            .await;
        let (mut app, mut rx) = mock_app(&server);
        let mut demand = [false; ALL.len()];
        demand[Orders as usize] = true;
        demand[Positions as usize] = true;
        app.refresh.visible.set(demand);
        app.refresh.start = false;
        app.refresh_accounts();
        app.request_snapshot(Orders);
        for _ in 0..2 {
            let event = tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .unwrap()
                .unwrap();
            app.on_event(event);
        }
        assert!(app.orders.is_some() && app.positions.is_some());
        let start = Instant::now();
        for seconds in 1..=3600 {
            // Midnight IST, weekday.
            app.refresh_at(start + Duration::from_secs(seconds), 66_600 + seconds);
            assert!(!app.refresh.slots.iter().any(|slot| slot.inflight));
        }
        orders.assert_calls_async(1).await;
        positions.assert_calls_async(1).await;
    }

    #[test]
    fn ticks_do_not_wake_accounts_and_local_actions_share_a_refresh_with_postbacks() {
        let mut app = test_app();
        let now = Instant::now();
        app.refresh = loaded(now);
        for price in [10.0, 11.0, 12.0] {
            app.on_event(AppEvent::Ws(TickerEvent::Ticks(vec![ltp_tick(
                408_065, price,
            )])));
        }
        assert_eq!(app.refresh.last_input, now);
        assert!(!app.refresh.due(now, || true).contains(&true));

        app.on_event(AppEvent::Data(DataEvent::OrderPlaced(Ok(
            data::OrderReply {
                order_id: "1".into(),
                slice_problems: None,
            },
        ))));
        let first = app.refresh.slots[Orders as usize].due.unwrap();
        app.on_event(AppEvent::Ws(TickerEvent::OrderUpdate(Box::new(
            sample_order("OPEN"),
        ))));
        assert!(!app.refresh.due(now, || true).contains(&true));
        let due = app.refresh.due(first, || true);
        assert!(due[Orders as usize] && due[Positions as usize]);
        assert!(!due[Mf as usize] && !due[Alerts as usize]);
    }

    #[test]
    fn startup_requests_only_shared_data_and_holdings_in_a_maximized_watchlist() {
        let mut app = test_app();
        app.set_pane(PaneId::TradingWatch);
        render(&app, 135, 36);
        let due = app.refresh.due(Instant::now(), || true);
        for r in ALL {
            assert_eq!(
                due[r as usize],
                matches!(r, Holdings | Mf | Margins | Alerts),
                "{r:?}"
            );
        }
    }

    #[test]
    fn ws_burst_during_fetch_preserves_the_trailing_fill() {
        let mut app = test_app();
        app.refresh = loaded(Instant::now());
        app.refresh.slots[Orders as usize].begin();
        let mut order = sample_order("COMPLETE");
        order.filled_quantity = 1.0;
        for _ in 0..3 {
            app.on_event(AppEvent::Ws(TickerEvent::OrderUpdate(Box::new(
                order.clone(),
            ))));
        }
        let now = Instant::now() + COALESCE;
        assert!(!app.refresh.due(now, || true)[Orders as usize]);
        app.on_event(AppEvent::Data(DataEvent::Orders(Ok(vec![]))));
        assert!(app.orders.is_none(), "superseded response");
        let due = app.refresh.due(now, || true);
        for r in [Orders, Positions, Holdings, Margins] {
            assert!(due[r as usize]);
        }
        app.refresh.slots[Orders as usize].begin();
        app.on_event(AppEvent::Data(DataEvent::Orders(Ok(vec![order]))));
        assert_eq!(app.orders.unwrap()[0].status, "COMPLETE");
        assert!(!app.refresh.due(now, || true)[Orders as usize]);
    }

    #[test]
    fn hidden_orders_wait_until_the_book_returns_and_reconnect_invalidates() {
        let mut app = test_app();
        let now = Instant::now();
        app.refresh = loaded(now);
        app.set_workspace(Preset::Portfolio);
        render(&app, 160, 45);
        app.order_changed(false);
        let due = app.refresh.due(now + Duration::from_secs(1), || true);
        assert!(due[Positions as usize] && due[Margins as usize]);
        assert!(!due[Orders as usize]);
        app.set_workspace(Preset::Orders);
        render(&app, 160, 45);
        assert!(app.refresh.due(now + Duration::from_secs(1), || true)[Orders as usize]);
        app.refresh = loaded(now);
        app.on_event(AppEvent::Ws(TickerEvent::Connected));
        assert!(!app.refresh.due(now, || false).contains(&true));
        app.on_event(AppEvent::Ws(TickerEvent::Reconnecting {
            attempt: 1,
            delay: Duration::from_secs(1),
            reason: "gap".into(),
        }));
        app.on_event(AppEvent::Ws(TickerEvent::Connected));
        assert_eq!(app.refresh.due(Instant::now(), || false), [true; ALL.len()]);
    }

    #[test]
    fn shared_books_check_age_on_workspace_activation_without_refetching_fresh_data() {
        let now = Instant::now();
        let mut state = loaded(now);
        state.workspace_changed();
        assert!(!state.due(now, || false).contains(&true));
        let later = now + Duration::from_secs(10);
        assert!(!state.due(later, || false).contains(&true));
        state.workspace_changed();
        let due = state.due(later, || false);
        assert!(due[Orders as usize] && due[Positions as usize]);
        assert!(!due[Margins as usize] && !due[Holdings as usize]);
    }

    #[test]
    fn retries_stop_and_manual_success_clears_stale_state() {
        let mut app = test_app();
        let start = Instant::now();
        app.refresh = loaded(start);
        for delay in [0, 2, 12] {
            let now = start + Duration::from_secs(delay);
            let slot = &mut app.refresh.slots[Positions as usize];
            if delay > 0 {
                assert!(slot.ready(now));
            }
            slot.begin();
            slot.complete(now, false);
            assert!(!slot.ready(now));
            assert_eq!(app.stale_account(), Some("positions stale"));
        }
        let slot = &mut app.refresh.slots[Positions as usize];
        assert!(!slot.ready(start + Duration::from_secs(600)));
        slot.begin();
        slot.complete(start, true);
        assert_eq!(app.stale_account(), None);
    }

    #[tokio::test]
    async fn evening_alert_fallback_respects_commodity_hours() {
        let server = httpmock::MockServer::start_async().await;
        let (mut app, _rx) = mock_app(&server);
        let now = Instant::now();
        app.refresh = loaded(now);
        app.set_alerts(vec![server_alert("INFY", "NSE", ">", 1.0)]);
        let evening = 45_000; // 18:00 IST on a Thursday
        app.refresh_at(now + Duration::from_secs(61), evening);
        assert!(!app.refresh.slots[Alerts as usize].inflight);
        app.set_alerts(vec![server_alert("GOLD", "MCX", ">", 1.0)]);
        app.refresh_at(now + Duration::from_secs(61), evening);
        assert!(app.refresh.slots[Alerts as usize].inflight);
    }
}
