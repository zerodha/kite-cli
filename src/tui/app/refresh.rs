//! One account snapshot per resource per session. Rendering records demand,
//! while the event loop owns all scheduling and network dispatch.
use super::{App, charts::now_epoch};
use crate::instruments::last_publication_cutoff;
use crate::tui::{
    bids,
    data::{self, DataEvent},
    event::WsState,
    format,
    settings::PollIntervals,
    workspace::{Band, PaneId, Resolved},
};
use std::cell::Cell;
use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

const IDLE: Duration = Duration::from_secs(300);
const CONNECT_GRACE: Duration = Duration::from_secs(1);
const COALESCE: Duration = Duration::from_millis(300);
// Postbacks can go missing, and nothing announces a GTT edited elsewhere, so a
// book on screen is still checked this often while the ticker is connected.
const RECONCILE: Duration = Duration::from_secs(60);
const SUSPEND_GAP: Duration = Duration::from_secs(30);
// Kite allows ten requests a second, and other panes need some of them. This
// lets every book start at once, but holds a second round back.
const STARTS_PER_SECOND: usize = ALL.len();

use Resource::{Alerts, Auctions, Gtt, Holdings, Margins, Mf, Orders, Positions};
pub(super) use data::Resource;
const ALL: [Resource; 8] = [
    Orders, Positions, Holdings, Mf, Margins, Auctions, Gtt, Alerts,
];

impl Resource {
    fn label(self) -> &'static str {
        match self {
            Orders => "orders",
            Positions => "positions",
            Holdings => "holdings",
            Mf => "MF",
            Margins => "funds",
            Auctions => "auctions",
            Gtt => "GTT",
            Alerts => "alerts",
        }
    }
}

/// What the header says about the account.
#[derive(Default)]
pub(in crate::tui) struct AccountStatus {
    pub(in crate::tui) updated: Option<u64>,
    pub(in crate::tui) available: Option<f64>,
    pub(in crate::tui) stale: Option<String>,
}

// Only a postback with an instrument token narrows the affected positions.
// Unknown changes, local writes and reconnects cover the entire book.
#[derive(PartialEq)]
enum Changes {
    All,
    Instruments(HashSet<u32>),
}

impl Changes {
    fn excludes(&self, token: u32) -> bool {
        matches!(self, Self::Instruments(tokens) if token != 0 && !tokens.contains(&token))
    }
}

#[derive(Default, PartialEq)]
enum ReadState {
    #[default]
    Idle,
    Pending(Changes),
    BeforeGap,
}

#[derive(Default)]
struct Snapshot {
    fetched: Option<Instant>,
    updated: Option<u64>,
    // Each resource has one fixed GET per App session. The book in App is the
    // cached value. Never share validators across logins or query variants.
    etag: Option<kiteconnect::EntityTag>,
    read: ReadState,
    dirty: Option<Changes>,
    manual: bool,
    // Retrying resets the failure count, but only a successful read clears staleness.
    stale: bool,
    failures: u8,
    due: Option<Instant>,
}

impl Snapshot {
    fn inflight(&self) -> bool {
        self.read != ReadState::Idle
    }

    fn invalidate(&mut self, when: Instant) {
        self.invalidate_for(when, 0);
    }

    fn invalidate_for(&mut self, when: Instant, token: u32) {
        // An event can neither postpone a pending read nor bypass failure backoff.
        if self.failures > 2 && !self.inflight() && self.due.is_some_and(|at| when >= at) {
            self.retry(when);
        } else if self.dirty.is_none() {
            self.due = Some(when);
        }
        if token == 0 {
            self.dirty = Some(Changes::All);
        } else if let Changes::Instruments(tokens) = self
            .dirty
            .get_or_insert_with(|| Changes::Instruments(HashSet::new()))
        {
            tokens.insert(token);
        }
    }

    fn affects(&self, token: u32) -> bool {
        self.dirty.as_ref().is_some_and(|c| !c.excludes(token))
            || match &self.read {
                ReadState::Idle => false,
                ReadState::Pending(changes) => !changes.excludes(token),
                ReadState::BeforeGap => true,
            }
    }

    fn retry(&mut self, now: Instant) {
        self.failures = 0;
        self.due = Some(now);
    }

    fn ready(&self, now: Instant) -> bool {
        !self.inflight()
            && (self.dirty.is_some() || self.fetched.is_none())
            && self.failures <= 2
            && self.due.is_none_or(|at| now >= at)
    }

    fn begin(&mut self) {
        self.read = ReadState::Pending(self.dirty.take().unwrap_or(Changes::All));
        self.manual = false;
        self.due = None;
    }

    // Reads are single-flight, so each success advances the book. Preserve
    // any invalidation received since dispatch for one trailing read.
    fn complete(&mut self, now: Instant, success: bool) {
        if !self.inflight() {
            self.dirty = None;
        }
        self.stale = !success || self.read == ReadState::BeforeGap;
        self.read = ReadState::Idle;
        if success {
            self.fetched = Some(now);
            if !self.stale {
                self.updated = Some(now_epoch());
            }
            self.failures = 0;
        } else {
            self.dirty = Some(Changes::All);
            self.failures = self.failures.saturating_add(1);
            self.due = Some(now + Duration::from_secs(if self.failures == 1 { 2 } else { 10 }));
        }
    }
}

// Ignore transport timestamps on repeated postbacks, but preserve modifications
// even when the exchange reports the same status and cumulative fill.
#[derive(PartialEq)]
struct OrderState {
    terms: OrderTerms,
    status: String,
    average: f64,
    ttl: Option<i64>,
    message: Option<String>,
    gtt: bool,
    auction: bool,
}

/// The part that a postback and the order book report alike. Their statuses
/// differ: a postback calls a modified order `UPDATE`, the book calls it `OPEN`.
#[derive(PartialEq)]
struct OrderTerms {
    quantity: f64,
    filled: f64,
    pending: f64,
    cancelled: f64,
    price: f64,
    trigger: f64,
    disclosed: f64,
    order_type: String,
    validity: String,
    product: String,
}

impl OrderTerms {
    fn of(order: &data::Order) -> Self {
        Self {
            quantity: order.quantity,
            filled: order.filled_quantity,
            pending: order.pending_quantity,
            cancelled: order.cancelled_quantity,
            price: order.price,
            trigger: order.trigger_price,
            disclosed: order.disclosed_quantity,
            order_type: order.order_type.clone(),
            validity: order.validity.clone(),
            product: order.product.clone(),
        }
    }
}

fn alert_session_open(exchange: &str, epoch: u64) -> bool {
    let venue = if exchange.eq_ignore_ascii_case("INDICES") {
        "NSE"
    } else {
        exchange
    };
    format::exchange_session_open(venue, epoch)
}

type Demand = [bool; ALL.len()];

pub(super) struct Refresh {
    slots: Box<[Snapshot; ALL.len()]>,
    recent_orders: VecDeque<(String, OrderState)>,
    starts: VecDeque<Instant>,
    manual_movers: bool,
    visible: Cell<Demand>,
    previous: Demand,
    intervals: PollIntervals,
    last_input: Instant,
    // The monotonic and wall clocks when the schedule last ran.
    clock: Option<(Instant, u64)>,
    wake: bool,
    start: bool,
}

impl Refresh {
    pub(super) fn new(intervals: PollIntervals) -> Self {
        Self {
            slots: Box::default(),
            recent_orders: VecDeque::new(),
            starts: VecDeque::new(),
            manual_movers: false,
            visible: Cell::default(),
            previous: Default::default(),
            intervals,
            last_input: Instant::now(),
            clock: None,
            wake: false,
            start: true,
        }
    }

    pub(super) fn input(&mut self, now: Instant) {
        self.wake |= now.duration_since(self.last_input) >= IDLE;
        self.last_input = now;
    }

    /// Whether every book is out of date because the computer slept or a new day
    /// began. `Instant` stops during sleep on Linux and macOS, so no age shows it.
    fn clock_jumped(&mut self, now: Instant, epoch: u64) -> bool {
        let Some((instant, wall)) = self.clock.replace((now, epoch)) else {
            return false;
        };
        let slept = Duration::from_secs(epoch.saturating_sub(wall))
            .saturating_sub(now.duration_since(instant))
            >= SUSPEND_GAP;
        slept || last_publication_cutoff(epoch) > last_publication_cutoff(wall)
    }

    fn invalidate_all(&mut self, now: Instant) {
        self.recent_orders.clear();
        for slot in &mut *self.slots {
            slot.invalidate(now);
        }
    }

    fn reserve(&mut self, now: Instant, count: usize) -> bool {
        self.starts
            .retain(|at| now.saturating_duration_since(*at) < Duration::from_secs(1));
        if self.starts.len() + count > STARTS_PER_SECOND {
            return false;
        }
        self.starts.extend(std::iter::repeat_n(now, count));
        true
    }

    /// Forgets a postback that the order book has moved on from. An update went
    /// missing in between, so the same postback again would be news.
    fn reconcile_orders(&mut self, orders: &[data::Order]) {
        // A read with an update still pending may be older than that update.
        if self.slots[Orders as usize].dirty.is_some() {
            return;
        }
        self.recent_orders.retain(|(id, seen)| {
            orders
                .iter()
                .find(|order| order.order_id == *id)
                .is_none_or(|order| seen.terms == OrderTerms::of(order))
        });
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

    /// How old a resource on screen may get before it is read again.
    fn interval(&self, resource: Resource, now: Instant, live: bool, open: bool) -> Duration {
        let mut interval = self.age_limit(resource);
        // Kite sends no postback for an alert, and its bell is for someone who
        // has looked away, so neither a live ticker nor idling slows this check.
        if resource != Alerts {
            if live {
                interval = interval.max(RECONCILE);
            }
            if now.duration_since(self.last_input) >= IDLE {
                interval = (interval * 6).min(Duration::from_secs(crate::tui::settings::MAX_POLL));
            }
        }
        if !open {
            interval = interval.max(IDLE);
        }
        interval
    }

    fn due(&mut self, now: Instant, live: bool, open: impl Fn(Resource) -> bool) -> Demand {
        let mut due = [false; ALL.len()];
        let visible = self.visible.get();
        for resource in ALL {
            let i = resource as usize;
            let slot = &self.slots[i];
            if slot.manual {
                due[i] = !slot.inflight();
                continue;
            }
            let initial =
                matches!(resource, Holdings | Mf) && slot.fetched.is_none() && slot.failures <= 2;
            if !visible[i] && !initial {
                continue;
            }
            let age = self.slots[i].fetched.map(|at| now.duration_since(at));
            let activate = self.wake || (visible[i] && !self.previous[i]);
            // MF holdings refresh on demand after the initial load.
            let expired = resource != Mf
                && age.is_some_and(|elapsed| {
                    (activate && elapsed >= self.age_limit(resource))
                        || elapsed >= self.interval(resource, now, live, false)
                        || (elapsed >= self.interval(resource, now, live, true) && open(resource))
                });
            let slot = &mut self.slots[i];
            if !slot.inflight() && slot.dirty.is_none() && expired {
                slot.invalidate(now);
            }
            // An outage must not leave a book stale until the next key press.
            let resume = slot.due.is_some_and(|at| now >= at + IDLE);
            if !slot.inflight() && slot.failures > 2 && (activate || resume) {
                slot.retry(now);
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

    pub(in crate::tui) fn funds_stale(&self) -> bool {
        self.refresh.slots[Margins as usize].stale
    }

    pub(in crate::tui) fn available_funds(&self) -> Option<f64> {
        self.margin_available.filter(|_| !self.funds_stale())
    }

    pub(in crate::tui) fn account_status(&self) -> AccountStatus {
        let visible = self.refresh.visible.get();
        let mut stale = ALL
            .into_iter()
            .filter(|&r| visible[r as usize] && self.refresh.slots[r as usize].stale);
        let label = stale.next().map(|first| match stale.count() {
            0 => format!("{} stale", first.label()),
            others => format!("{} books stale", others + 1),
        });
        let focused = match self.focused_pane() {
            PaneId::OverviewPositions | PaneId::PortfolioPositions => Some(Positions),
            PaneId::OverviewHoldings | PaneId::PortfolioHoldings => Some(Holdings),
            PaneId::TradingOrders | PaneId::OrdersBook => Some(Orders),
            PaneId::PortfolioMf => Some(Mf),
            PaneId::PortfolioFunds => Some(Margins),
            PaneId::OrdersGtt => Some(Gtt),
            PaneId::OrdersAlerts => Some(Alerts),
            PaneId::InvestBids if self.bids_pane.section() == bids::Section::Auctions => {
                Some(Auctions)
            }
            _ => None,
        };
        AccountStatus {
            updated: focused.and_then(|r| self.refresh.slots[r as usize].updated),
            available: self.available_funds(),
            stale: label,
        }
    }

    // Never replay a trading key after a refresh. The selected row may have
    // moved, disappeared or changed quantity while the request was in flight.
    pub(super) fn ticket_ready(&mut self, resource: Resource) -> bool {
        let token = if resource == Positions {
            self.selected_position_in(PaneId::PortfolioPositions)
                .map_or(0, |row| row.instrument_token)
        } else {
            0
        };
        let limit = self.refresh.age_limit(resource);
        let slot = &mut self.refresh.slots[resource as usize];
        if !slot.stale
            && !slot.affects(token)
            && slot
                .updated
                .is_none_or(|at| now_epoch().abs_diff(at) < limit.as_secs())
        {
            return true;
        }
        if !slot.inflight() {
            slot.retry(Instant::now());
            slot.dirty.get_or_insert(Changes::All);
        }
        self.toast(
            super::ToastLevel::Info,
            format!(
                "refreshing {}, review the row and try again",
                resource.label()
            ),
        );
        false
    }

    pub(in crate::tui) fn refresh_accounts(&mut self) {
        self.refresh_at(Instant::now(), now_epoch());
    }

    fn refresh_at(&mut self, now: Instant, epoch: u64) {
        if self.refresh.clock_jumped(now, epoch) {
            // A clock change is not evidence of an account change. Warn without
            // scheduling reads. A request started before sleep can also be old.
            self.refresh.recent_orders.clear();
            for slot in &mut *self.refresh.slots {
                if slot.fetched.is_some() {
                    slot.stale = true;
                }
                if slot.inflight() {
                    slot.read = ReadState::BeforeGap;
                }
            }
        }
        // Prefer subscribing before the snapshot. Still load the UI if the
        // handshake stalls, then reconcile the early reads on connection.
        if self.refresh.start
            && self.ws_state == WsState::Connecting
            && now.duration_since(self.started_at) < CONNECT_GRACE
        {
            return;
        }
        let alerts = self.alerts.as_deref().unwrap_or_default();
        let open = |resource| {
            if resource != Alerts {
                // Commodity hours cover those of every other exchange.
                return format::exchange_session_open("MCX", epoch);
            }
            alerts.iter().any(|a| {
                data::alert_is_enabled(a)
                    && (alert_session_open(&a.lhs_exchange, epoch)
                        || a.rhs_exchange
                            .as_ref()
                            .is_some_and(|ex| alert_session_open(ex, epoch)))
            })
        };
        let live = self.ws_state == WsState::Connected;
        let due = self.refresh.due(now, live, open);
        let mut pending = ALL;
        pending.sort_by_key(|&r| {
            let slot = &self.refresh.slots[r as usize];
            (!slot.manual, slot.due)
        });
        for r in pending {
            // A book that has to wait stays due for the next pass.
            if due[r as usize] && self.refresh.reserve(now, 1) {
                self.dispatch_snapshot(r);
            }
        }
        // An Overview refresh can fetch presets and both gainers and losers.
        if self.refresh.manual_movers && self.refresh.reserve(now, 3) {
            self.refresh.manual_movers = false;
            self.refresh_movers();
        }
    }

    pub(super) fn reconcile_initial_connection(&mut self) {
        let now = Instant::now();
        for r in [Orders, Positions, Margins, Holdings, Auctions, Gtt] {
            let slot = &mut self.refresh.slots[r as usize];
            if slot.inflight() || slot.fetched.is_some() {
                slot.invalidate(now);
            }
        }
    }

    pub(super) fn invalidate_accounts(&mut self) {
        self.refresh.invalidate_all(Instant::now());
    }

    pub(super) fn order_changed(&mut self) {
        self.order_changed_for(0);
    }

    fn order_changed_for(&mut self, token: u32) {
        let at = Instant::now() + COALESCE;
        self.refresh.slots[Positions as usize].invalidate_for(at, token);
        for r in [Orders, Margins] {
            self.refresh.slots[r as usize].invalidate(at);
        }
    }

    pub(super) fn order_update(&mut self, order: data::Order) {
        let state = OrderState {
            terms: OrderTerms::of(&order),
            status: order.status,
            average: order.average_price,
            ttl: order.validity_ttl,
            message: order.status_message,
            gtt: order.meta.as_ref().is_some_and(|m| m.contains_key("gtt"))
                || order
                    .tag
                    .iter()
                    .chain(&order.tags)
                    .any(|tag| tag.eq_ignore_ascii_case("gtt")),
            auction: order.variety == "auction"
                || order.auction_number.as_ref().is_some_and(|n| !n.is_empty()),
        };
        // Bound memory independently of the size of the user's daily order book.
        let recent = &mut self.refresh.recent_orders;
        let index = recent.iter().position(|(id, _)| *id == order.order_id);
        let last = index.map(|i| &recent[i].1);
        if last == Some(&state) {
            return;
        }
        let new_fill = state.terms.filled > last.map_or(0.0, |old| old.terms.filled);
        let delivery = matches!(state.terms.product.as_str(), "CNC" | "MTF");
        let gtt = state.gtt && !last.is_some_and(|old| old.gtt);
        let auction = state.auction;
        let message = format!("order update: {} {}", order.tradingsymbol, state.status);
        if let Some(i) = index {
            recent.remove(i);
        }
        recent.push_front((order.order_id, state));
        recent.truncate(256);
        self.toast(super::ToastLevel::Info, message);
        self.order_changed_for(order.instrument_token);
        let at = Instant::now() + COALESCE;
        if new_fill && delivery {
            self.refresh.slots[Holdings as usize].invalidate(at);
        }
        if auction {
            self.refresh.slots[Auctions as usize].invalidate(at);
        }
        if gtt {
            self.refresh.slots[Gtt as usize].invalidate(at);
        }
    }

    pub(super) fn request_snapshot(&mut self, resource: Resource) {
        let slot = &mut self.refresh.slots[resource as usize];
        slot.manual = true;
        slot.invalidate(Instant::now());
    }

    pub(super) fn request_movers(&mut self) {
        self.refresh.manual_movers = true;
    }

    fn dispatch_snapshot(&mut self, resource: Resource) {
        let slot = &mut self.refresh.slots[resource as usize];
        slot.begin();
        let client = self.client.clone();
        let tx = self.events_tx.clone();
        let etag = slot.etag.clone();
        let requests = self.alert_fetch_requests.clone();
        tokio::spawn(async move {
            let event = resource.fetch(&client, etag, &requests).await;
            let _ = tx.send(event).await;
        });
    }

    pub(super) fn validated_snapshot(
        &mut self,
        resource: Resource,
        etag: kiteconnect::EntityTag,
        data: Option<DataEvent>,
    ) {
        let i = resource as usize;
        if let Some(event) = data {
            // Alert writes can supersede a list read before it arrives.
            let superseded = matches!(&event, DataEvent::Alerts {sequence, ..} if *sequence <= self.alerts_applied);
            self.on_data(event);
            let slot = &mut self.refresh.slots[i];
            if !superseded && !slot.stale && slot.dirty.is_none() {
                slot.etag = Some(etag);
            }
        } else {
            // A 304 confirms the existing rows. Do not rebuild indexes, move
            // selections or run alert notifications a second time.
            let slot = &mut self.refresh.slots[i];
            if slot.etag.as_ref() != Some(&etag) {
                // A local write retired the validator while this read was in flight.
                slot.read = ReadState::Idle;
                slot.invalidate(Instant::now());
                return;
            }
            slot.complete(Instant::now(), true);
            match resource {
                Holdings => self.holdings_error = None,
                Auctions => self.bids.auctions_error = None,
                Orders => {
                    if let Some(orders) = &self.orders {
                        self.refresh.reconcile_orders(orders);
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) fn changed(&mut self, resource: Resource) {
        let slot = &mut self.refresh.slots[resource as usize];
        // A local mutation can change the rows before a read completes.
        slot.etag = None;
        slot.invalidate(Instant::now());
    }

    pub(super) fn finish_snapshot(&mut self, event: &DataEvent) {
        let (r, ok) = match event {
            DataEvent::Orders(v) => (Orders, v.is_ok()),
            DataEvent::Positions(v) => (Positions, v.is_ok()),
            DataEvent::Holdings(v) => (Holdings, v.is_ok()),
            DataEvent::MfHoldings(v) => (Mf, v.is_ok()),
            DataEvent::Auctions(v) => (Auctions, v.is_ok()),
            DataEvent::Margins(v) => (Margins, v.is_ok()),
            DataEvent::Gtts(v) => (Gtt, v.is_ok()),
            DataEvent::Alerts { result, .. } => (Alerts, result.is_ok()),
            _ => return,
        };
        let slot = &mut self.refresh.slots[r as usize];
        // A replacement without an ETag must retire the previous validator.
        if ok {
            slot.etag = None;
        }
        slot.complete(Instant::now(), ok);
        if let DataEvent::Orders(Ok(orders)) = event {
            self.refresh.reconcile_orders(orders);
        }
    }
}

#[cfg(test)]
mod etag_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::test_support::{
        ltp_tick, mock_app, render, sample_order, server_alert, test_app,
    };
    use crate::tui::event::AppEvent;
    use crate::tui::workspace::Preset;
    use kiteconnect::TickerEvent;

    // Wednesday 2026-10-07 in IST.
    const MIDNIGHT: u64 = 1_791_345_600 - 9 * 3600 - 1800;
    const NOON: u64 = MIDNIGHT + 12 * 3600;

    fn loaded(now: Instant) -> Refresh {
        let mut state = Refresh::new(crate::tui::settings::Settings::default().poll_intervals());
        state.last_input = now;
        state.visible.set([true; ALL.len()]);
        assert_eq!(state.due(now, true, |_| false), [true; ALL.len()]);
        for slot in &mut *state.slots {
            slot.begin();
            slot.complete(now, true);
        }
        state
    }

    #[test]
    fn idle_slows_every_book_but_alerts_and_the_first_input_refreshes_once() {
        let start = Instant::now();
        let mut state = loaded(start);
        let now = start + IDLE;
        for at in [start, now] {
            assert_eq!(state.interval(Alerts, at, true, true), RECONCILE);
            assert_eq!(state.interval(Alerts, at, true, false), IDLE);
        }
        assert_eq!(state.interval(Orders, start, true, true), RECONCILE);
        assert_eq!(state.interval(Orders, now, true, true), RECONCILE * 6);
        let due = state.due(now, true, |_| true);
        for r in ALL {
            assert_eq!(due[r as usize], r == Alerts, "{r:?}");
        }
        state.input(now);
        let due = state.due(now, true, |_| true);
        for r in ALL {
            assert_eq!(due[r as usize], r != Mf);
        }
        for slot in &mut *state.slots {
            slot.begin();
            slot.complete(now, true);
        }
        state.input(now);
        assert!(!state.due(now, true, |_| true).contains(&true));
        state.intervals.gtt = Duration::from_secs(120);
        assert_eq!(
            state.interval(Gtt, now + IDLE, true, true),
            Duration::from_secs(600)
        );
    }

    /// Reads of each resource over an hour without input or events.
    fn reads(state: &mut Refresh, start: Instant, live: bool, open: bool) -> [u32; ALL.len()] {
        let mut reads = [0; ALL.len()];
        for second in 1..=3600 {
            let now = start + Duration::from_secs(second);
            for (i, due) in state.due(now, live, |_| open).into_iter().enumerate() {
                if due {
                    reads[i] += 1;
                    state.slots[i].begin();
                    state.slots[i].complete(now, true);
                }
            }
        }
        reads
    }

    #[test]
    fn a_book_on_screen_is_reconciled_without_any_event() {
        let start = Instant::now();
        let reads = |live, open, active| {
            let mut state = loaded(start);
            if active {
                state.last_input = start + Duration::from_secs(3600);
            }
            reads(&mut state, start, live, open)
        };
        // Orders, positions, holdings, MF, funds, auctions, GTT, alerts.
        assert_eq!(reads(true, true, true), [60, 60, 60, 0, 60, 60, 60, 60]);
        assert_eq!(reads(true, false, true), [12, 12, 12, 0, 12, 12, 12, 12]);
        assert_eq!(
            reads(false, true, true),
            [720, 720, 120, 0, 120, 120, 60, 60],
            "without postbacks, orders and positions poll as they used to"
        );
        for (open, alerts) in [(true, 60), (false, 12)] {
            let idle = reads(true, open, false);
            assert!((10..=14).contains(&idle[Orders as usize]), "{idle:?}");
            assert_eq!(idle[Alerts as usize], alerts);
        }
    }

    #[test]
    fn a_hidden_book_is_not_reconciled() {
        let start = Instant::now();
        let mut state = loaded(start);
        state.visible.set([false; ALL.len()]);
        assert_eq!(reads(&mut state, start, false, true), [0; ALL.len()]);
    }

    #[tokio::test]
    async fn a_manual_refresh_during_a_read_is_not_lost() {
        let server = httpmock::MockServer::start_async().await;
        let (mut app, _rx) = mock_app(&server);
        let now = Instant::now();
        app.refresh = loaded(now);
        app.request_snapshot(Orders);
        app.refresh_accounts();
        assert!(app.refresh.slots[Orders as usize].inflight());
        app.request_snapshot(Orders);
        app.request_snapshot(Orders);
        app.on_event(AppEvent::Data(DataEvent::Orders(Ok(vec![]))));
        let slot = &mut app.refresh.slots[Orders as usize];
        assert!(slot.ready(Instant::now()));
        slot.begin();
        slot.complete(Instant::now(), true);
        assert!(!slot.ready(Instant::now()), "one read answers every press");
    }

    #[test]
    fn a_batch_delete_reads_the_list_again_after_a_read_in_flight() {
        let mut app = test_app();
        app.refresh = loaded(Instant::now());
        app.refresh.slots[Gtt as usize].begin();
        app.on_event(AppEvent::Data(DataEvent::GttsDeleted(data::BatchResult {
            done: vec![1],
            failures: vec![],
        })));
        app.on_event(AppEvent::Data(DataEvent::Gtts(Ok(vec![]))));
        assert!(app.refresh.slots[Gtt as usize].ready(Instant::now()));
    }

    #[test]
    fn an_unreadable_postback_refreshes_every_book_it_could_have_changed() {
        let mut app = test_app();
        app.refresh = loaded(Instant::now());
        app.on_event(AppEvent::Ws(TickerEvent::InvalidOrderUpdate {
            error: "bad".into(),
            frame: String::new(),
        }));
        for r in [Orders, Positions, Margins, Holdings, Gtt] {
            assert!(app.refresh.slots[r as usize].dirty.is_some(), "{r:?}");
        }
    }

    #[test]
    fn stale_funds_stay_hidden_until_a_retry_succeeds() {
        let mut app = test_app();
        let start = Instant::now();
        app.refresh = loaded(start);
        app.margin_available = Some(5.0);
        let i = Margins as usize;
        for seconds in [0, 2, 12] {
            let slot = &mut app.refresh.slots[i];
            slot.begin();
            slot.complete(start + Duration::from_secs(seconds), false);
        }
        let resume = app.refresh.slots[i].due.unwrap() + IDLE;
        assert!(app.refresh.due(resume, true, |_| true)[i]);
        app.refresh.slots[i].begin();
        let status = app.account_status();
        assert_eq!(status.stale.as_deref(), Some("funds stale"));
        assert_eq!(status.available, None);

        app.refresh.slots[i].complete(resume, true);
        assert_eq!(app.account_status().stale, None);
        assert_eq!(app.account_status().available, Some(5.0));
    }

    #[test]
    fn the_header_counts_stale_books_and_drops_an_old_balance() {
        let mut app = test_app();
        let now = Instant::now();
        app.refresh = loaded(now);
        app.margin_available = Some(5.0);
        assert_eq!(app.account_status().available, Some(5.0));
        app.refresh.slots[Margins as usize].complete(now, false);
        let status = app.account_status();
        assert_eq!(status.available, None);
        assert_eq!(status.stale.as_deref(), Some("funds stale"));
        app.refresh.slots[Orders as usize].complete(now, false);
        let status = app.account_status();
        assert_eq!(status.stale.as_deref(), Some("2 books stale"));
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
        assert!(!app.refresh.due(now, true, |_| true).contains(&true));

        app.on_event(AppEvent::Data(DataEvent::OrderPlaced(Ok(
            data::OrderReply {
                order_id: "1".into(),
                switched_to_amo: false,
                slice_problems: None,
            },
        ))));
        let first = app.refresh.slots[Orders as usize].due.unwrap();
        app.on_event(AppEvent::Ws(TickerEvent::OrderUpdate(Box::new(
            sample_order("OPEN"),
        ))));
        assert!(!app.refresh.due(now, true, |_| true).contains(&true));
        let due = app.refresh.due(first, true, |_| true);
        assert!(due[Orders as usize] && due[Positions as usize]);
        assert!(!due[Mf as usize] && !due[Alerts as usize]);
    }

    #[test]
    fn startup_requests_only_shared_data_and_holdings_in_a_maximized_watchlist() {
        let mut app = test_app();
        app.set_pane(PaneId::TradingWatch);
        render(&app, 135, 36);
        let due = app.refresh.due(Instant::now(), true, |_| true);
        for r in ALL {
            assert_eq!(
                due[r as usize],
                matches!(r, Holdings | Mf | Margins | Alerts),
                "{r:?}"
            );
        }
    }

    #[tokio::test]
    async fn delayed_initial_connection_reconciles_completed_and_pending_reads() {
        let server = httpmock::MockServer::start_async().await;
        let (mut app, _rx) = mock_app(&server);
        let start = app.started_at;
        render(&app, 135, 36);
        app.refresh_at(start, NOON);
        assert!(!app.refresh.slots.iter().any(Snapshot::inflight));
        app.refresh_at(start + CONNECT_GRACE, NOON);
        assert!(app.refresh.slots[Orders as usize].inflight());
        assert!(app.refresh.slots[Positions as usize].inflight());
        app.on_event(AppEvent::Data(DataEvent::Orders(Ok(vec![]))));
        app.on_event(AppEvent::Ws(TickerEvent::Connected));
        let now = Instant::now();
        let due = app.refresh.due(now, true, |_| false);
        assert!(due[Orders as usize]);
        assert!(!due[Positions as usize]);
        let positions = &mut app.refresh.slots[Positions as usize];
        positions.complete(now, true);
        assert!(positions.ready(now), "read started before the handshake");
    }

    #[test]
    fn early_handshake_needs_only_the_initial_snapshot() {
        let mut app = test_app();
        app.on_event(AppEvent::Ws(TickerEvent::Connected));
        assert!(!app.refresh.slots.iter().any(|s| s.dirty.is_some()));
        render(&app, 135, 36);
        let now = Instant::now();
        let due = app.refresh.due(now, true, |_| false);
        assert!(due[Orders as usize] && due[Positions as usize]);
        for slot in &mut *app.refresh.slots {
            slot.begin();
            slot.complete(now, true);
        }
        assert!(!app.refresh.due(now, true, |_| false).contains(&true));
    }

    #[test]
    fn sustained_updates_advance_the_book_and_keep_one_trailing_read() {
        let mut app = test_app();
        app.refresh = loaded(Instant::now());
        let mut order = sample_order("OPEN");
        order.quantity = 10.0;
        for fill in 1..=5 {
            let mut previous = order.clone();
            previous.filled_quantity = f64::from(fill - 1);
            app.refresh.slots[Orders as usize].begin();
            order.filled_quantity = f64::from(fill);
            app.order_update(order.clone());
            app.on_event(AppEvent::Data(DataEvent::Orders(Ok(vec![previous]))));
            assert_eq!(
                app.orders.as_ref().unwrap()[0].filled_quantity.to_bits(),
                f64::from(fill - 1).to_bits()
            );
            assert!(app.refresh.slots[Orders as usize].ready(Instant::now() + COALESCE));
        }
        let slot = &mut app.refresh.slots[Orders as usize];
        slot.begin();
        slot.complete(Instant::now(), true);
        assert!(!slot.ready(Instant::now() + COALESCE));
    }

    #[test]
    fn updates_cannot_mask_errors_or_shorten_retry_backoff() {
        let mut slot = Snapshot::default();
        let now = Instant::now();
        slot.begin();
        slot.invalidate(now);
        slot.complete(now, false);
        slot.invalidate(now + COALESCE);
        assert_eq!(slot.failures, 1);
        assert!(!slot.ready(now + Duration::from_secs(1)));
        assert!(slot.ready(now + Duration::from_secs(2)));
    }

    #[test]
    fn overdue_alert_check_respects_exhausted_retries() {
        let now = Instant::now();
        let mut state = loaded(now);
        let start = now + Duration::from_secs(60);
        let slot = &mut state.slots[Alerts as usize];
        for seconds in [0, 2, 12] {
            slot.begin();
            slot.complete(start + Duration::from_secs(seconds), false);
        }
        assert!(!state.due(start + Duration::from_secs(23), true, |_| true)[Alerts as usize]);
        assert!(state.due(start + Duration::from_secs(22) + IDLE, true, |_| true)[Alerts as usize]);
    }

    #[test]
    fn duplicate_fills_are_quiet_and_changes_only_refresh_related_books() {
        let mut app = test_app();
        app.refresh = loaded(Instant::now());
        let mut order = sample_order("OPEN");
        order.quantity = 3.0;
        order.filled_quantity = 1.0;
        order.auction_number = None;
        order.meta = None;
        order.tag = None;
        let check = |app: &mut App, expected: &[Resource]| {
            let now = Instant::now() + COALESCE;
            let due = app.refresh.due(now, true, |_| true);
            for r in ALL {
                assert_eq!(due[r as usize], expected.contains(&r), "{r:?}");
                if due[r as usize] {
                    let slot = &mut app.refresh.slots[r as usize];
                    slot.begin();
                    slot.complete(now, true);
                }
            }
        };
        app.order_update(order.clone());
        check(&mut app, &[Orders, Positions, Margins, Holdings]);
        for _ in 0..40 {
            app.order_update(order.clone());
        }
        check(&mut app, &[]);
        order.price += 1.0;
        app.order_update(order.clone());
        check(&mut app, &[Orders, Positions, Margins]);
        order.filled_quantity = 2.0;
        app.order_update(order.clone());
        check(&mut app, &[Orders, Positions, Margins, Holdings]);
        let mut other = order.clone();
        other.order_id = "other".into();
        other.product = "MIS".into();
        other.meta = Some([("gtt".into(), serde_json::json!(123))].into());
        app.order_update(other);
        check(&mut app, &[Orders, Positions, Margins, Gtt]);
        app.order_update(order.clone());
        check(&mut app, &[]);
        order.variety = "auction".into();
        order.order_id = "auction".into();
        app.order_update(order);
        check(&mut app, &[Orders, Positions, Margins, Auctions, Holdings]);
    }

    #[tokio::test]
    async fn either_index_operand_uses_equity_hours() {
        let server = httpmock::MockServer::start_async().await;
        for lhs in [true, false] {
            let (mut app, _rx) = mock_app(&server);
            let now = Instant::now();
            app.refresh = loaded(now);
            let mut alert = server_alert(
                "NIFTY 50",
                if lhs { "INDICES" } else { "unknown" },
                ">",
                1.0,
            );
            alert.rhs_exchange = (!lhs).then(|| "INDICES".into());
            app.set_alerts(vec![alert]);
            let at = now + Duration::from_secs(61);
            app.refresh_at(at, 45_000); // 18:00 IST, Thursday
            assert!(!app.refresh.slots[Alerts as usize].inflight());
            app.refresh_at(at, 16_200); // 10:00 IST, Thursday
            assert!(app.refresh.slots[Alerts as usize].inflight());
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
        assert!(!app.refresh.due(now, true, |_| true)[Orders as usize]);
        app.on_event(AppEvent::Data(DataEvent::Orders(Ok(vec![]))));
        assert!(
            app.orders.as_ref().is_some_and(Vec::is_empty),
            "show progress during slow reads"
        );
        let due = app.refresh.due(now, true, |_| true);
        for r in [Orders, Positions, Holdings, Margins] {
            assert!(due[r as usize]);
        }
        app.refresh.slots[Orders as usize].begin();
        app.on_event(AppEvent::Data(DataEvent::Orders(Ok(vec![order]))));
        assert_eq!(app.orders.unwrap()[0].status, "COMPLETE");
        assert!(!app.refresh.due(now, true, |_| true)[Orders as usize]);
    }

    #[test]
    fn hidden_orders_wait_until_the_book_returns_and_reconnect_invalidates() {
        let mut app = test_app();
        let now = Instant::now();
        app.refresh = loaded(now);
        app.set_workspace(Preset::Portfolio);
        render(&app, 160, 45);
        app.order_changed();
        let due = app
            .refresh
            .due(now + Duration::from_secs(1), true, |_| true);
        assert!(due[Positions as usize] && due[Margins as usize]);
        assert!(!due[Orders as usize]);
        app.set_workspace(Preset::Orders);
        render(&app, 160, 45);
        assert!(
            app.refresh
                .due(now + Duration::from_secs(1), true, |_| true)[Orders as usize]
        );
        app.refresh = loaded(now);
        app.ws_state = WsState::Connected;
        app.on_event(AppEvent::Ws(TickerEvent::Connected));
        assert!(!app.refresh.due(now, true, |_| false).contains(&true));
        app.on_event(AppEvent::Ws(TickerEvent::Reconnecting {
            attempt: 1,
            delay: Duration::from_secs(1),
            reason: "gap".into(),
        }));
        app.on_event(AppEvent::Ws(TickerEvent::Connected));
        assert_eq!(
            app.refresh.due(Instant::now(), true, |_| false),
            [true; ALL.len()]
        );
    }

    #[test]
    fn shared_books_check_age_on_workspace_activation_without_refetching_fresh_data() {
        let now = Instant::now();
        let mut state = loaded(now);
        state.workspace_changed();
        assert!(!state.due(now, true, |_| false).contains(&true));
        let later = now + Duration::from_secs(10);
        assert!(!state.due(later, true, |_| false).contains(&true));
        state.workspace_changed();
        let due = state.due(later, true, |_| false);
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
            assert_eq!(
                app.account_status().stale.as_deref(),
                Some("positions stale")
            );
        }
        let slot = &mut app.refresh.slots[Positions as usize];
        assert!(!slot.ready(start + Duration::from_secs(600)));
        slot.begin();
        slot.complete(start, true);
        assert_eq!(app.account_status().stale, None);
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
        assert!(!app.refresh.slots[Alerts as usize].inflight());
        app.set_alerts(vec![server_alert("GOLD", "MCX", ">", 1.0)]);
        app.refresh_at(now + Duration::from_secs(61), evening);
        assert!(app.refresh.slots[Alerts as usize].inflight());
    }

    /// An app with every book read at `now`, whose clock last read `epoch`.
    fn app_at(server: &httpmock::MockServer, now: Instant, epoch: u64) -> App {
        let (mut app, _rx) = mock_app(server);
        app.refresh = loaded(now);
        app.refresh_at(now, epoch);
        assert!(!app.refresh.slots.iter().any(Snapshot::inflight));
        app
    }

    #[tokio::test]
    async fn sleep_and_day_changes_warn_without_starting_reads() {
        let server = httpmock::MockServer::start_async().await;
        let now = Instant::now();
        for elapsed in [7200, 86400] {
            let mut app = app_at(&server, now, NOON);
            let funds = &mut app.refresh.slots[Margins as usize];
            funds.updated = Some(NOON);
            funds.begin();
            app.refresh_at(now + Duration::from_secs(1), NOON + elapsed);
            let funds = &mut app.refresh.slots[Margins as usize];
            funds.complete(now, true);
            assert_eq!(funds.updated, Some(NOON));
            assert!(
                app.refresh
                    .slots
                    .iter()
                    .all(|s| s.stale && !s.inflight() && s.dirty.is_none())
            );
            assert!(app.funds_stale());
        }
    }

    #[test]
    fn hidden_positions_wait_for_the_view_even_after_an_order() {
        let mut app = test_app();
        app.refresh = loaded(Instant::now());
        app.set_workspace(Preset::Orders);
        render(&app, 160, 45);
        app.order_update(sample_order("COMPLETE"));
        let at = Instant::now() + COALESCE;
        assert!(!app.refresh.due(at, true, |_| true)[Positions as usize]);
        assert!(!app.ticket_ready(Positions));
        app.set_workspace(Preset::Portfolio);
        render(&app, 160, 45);
        assert!(app.refresh.due(at, true, |_| true)[Positions as usize]);
    }

    #[test]
    fn unrelated_fills_do_not_block_a_fresh_exit() {
        use crate::tui::app::{
            Modal,
            test_support::{char_key, position},
        };
        let mut app = test_app();
        app.list_contracts_for_test(&[("NSE", "HELD", 1)]);
        app.set_pane(PaneId::PortfolioPositions);
        let mut book = data::test_models::positions();
        let mut row = position("HELD", 1, 5, 0.0, 100.0, 100.0);
        row.exchange = "NSE".into();
        row.product = "CNC".into();
        book.net = vec![row];
        app.on_data(DataEvent::Positions(Ok(book.clone())));
        for n in 1..=30 {
            let mut fill = sample_order("UPDATE");
            fill.tradingsymbol = "OTHER".into();
            fill.filled_quantity = f64::from(n);
            app.order_update(fill);
            if n > 1 {
                app.on_data(DataEvent::Positions(Ok(book.clone())));
            }
            app.on_key(char_key('x'));
            assert!(matches!(app.modals.pop(), Some(Modal::Ticket(_))));
            app.refresh.slots[Positions as usize].begin();
            assert!(app.ticket_ready(Positions));
        }
        let mut fill = sample_order("COMPLETE");
        fill.instrument_token = 1;
        app.order_update(fill);
        app.on_data(DataEvent::Positions(Ok(book.clone())));
        app.on_key(char_key('x'));
        assert!(app.modals.is_empty());
        app.refresh.slots[Positions as usize].begin();
        assert!(!app.ticket_ready(Positions));
        app.on_data(DataEvent::Positions(Ok(book)));
        assert!(app.ticket_ready(Positions));
    }

    #[test]
    fn hidden_holdings_stop_after_the_initial_retries() {
        let start = Instant::now();
        for r in [Holdings, Mf] {
            let mut state =
                Refresh::new(crate::tui::settings::Settings::default().poll_intervals());
            let i = r as usize;
            for second in [0, 2, 12] {
                let at = start + Duration::from_secs(second);
                assert!(state.due(at, true, |_| false)[i]);
                state.slots[i].begin();
                state.slots[i].complete(at, false);
            }
            let later = start + IDLE * 3;
            state.input(later);
            assert!(!state.due(later, true, |_| true)[i]);
            let mut visible = state.visible.get();
            visible[i] = true;
            state.visible.set(visible);
            assert!(state.due(later, true, |_| true)[i]);
        }
    }

    #[tokio::test]
    async fn repeated_manual_reads_share_the_scheduled_budget() {
        let server = httpmock::MockServer::start_async().await;
        let now = Instant::now();
        let mut app = app_at(&server, now, NOON);
        app.refresh.starts.extend([now; STARTS_PER_SECOND]);
        app.refresh.visible.set([false; ALL.len()]);
        for _ in 0..3 {
            app.request_snapshot(Alerts);
            app.refresh_at(now + COALESCE, NOON);
            assert!(!app.refresh.slots[Alerts as usize].inflight());
        }
        let later = now + Duration::from_secs(1);
        app.refresh_at(later, NOON);
        assert!(app.refresh.slots[Alerts as usize].inflight());
        app.refresh.slots[Alerts as usize].complete(later, true);
        app.refresh_at(later, NOON);
        assert_eq!(app.refresh.starts.len(), 1);
    }

    #[test]
    fn trading_keys_refresh_only_the_book_the_ticket_uses() {
        for (pane, key, book) in [
            (PaneId::PortfolioPositions, 'x', Positions),
            (PaneId::PortfolioHoldings, 's', Holdings),
            (PaneId::PortfolioHoldings, 'g', Holdings),
            (PaneId::OrdersBook, 'm', Orders),
            (PaneId::OrdersGtt, 'm', Gtt),
            (PaneId::InvestBids, 's', Auctions),
            (PaneId::TradingOrders, 'm', Orders),
        ] {
            let mut app = test_app();
            app.refresh = loaded(Instant::now());
            app.set_pane(pane);
            if book == Auctions {
                app.bids_pane.set_section(bids::Section::Auctions);
            }
            let at = now_epoch() - 600;
            app.refresh.slots[book as usize].updated = Some(at);
            assert_eq!(app.account_status().updated, Some(at));
            app.key_pane(pane, super::super::test_support::char_key(key));
            assert!(app.modals.is_empty());
            for r in ALL {
                assert_eq!(app.refresh.slots[r as usize].dirty.is_some(), r == book);
            }
        }
    }

    #[test]
    fn trading_waits_for_a_successful_read_of_the_relevant_book() {
        let mut app = test_app();
        let now = Instant::now();
        app.refresh = loaded(now);
        for r in [Positions, Holdings, Orders, Auctions, Gtt] {
            let i = r as usize;
            app.refresh.slots[i].updated = Some(now_epoch() - 600);
            assert!(!app.ticket_ready(r));
            assert!(app.refresh.slots[i].dirty.is_some());
            app.refresh.slots[i].begin();
            assert!(!app.ticket_ready(r));
            assert!(app.refresh.slots[i].dirty.is_none());
            app.refresh.slots[i].complete(now, false);
            assert!(!app.ticket_ready(r));
            app.refresh.slots[i].begin();
            app.refresh.slots[i].complete(now, true);
            assert!(app.ticket_ready(r));
        }
    }

    #[tokio::test]
    async fn the_oldest_due_read_gets_the_last_available_start() {
        let server = httpmock::MockServer::start_async().await;
        let now = Instant::now();
        let mut app = app_at(&server, now, NOON);
        app.refresh.starts.extend([now; STARTS_PER_SECOND - 1]);
        app.refresh.slots[Alerts as usize].invalidate(now);
        let later = now + COALESCE;
        app.refresh.slots[Orders as usize].invalidate(later);
        app.refresh_at(later, NOON);
        assert!(app.refresh.slots[Alerts as usize].inflight());
        assert!(!app.refresh.slots[Orders as usize].inflight());
    }

    #[test]
    fn an_order_changed_back_after_a_missed_update_is_not_a_duplicate() {
        let mut app = test_app();
        app.refresh = loaded(Instant::now());
        let priced = |price| {
            let mut order = sample_order("OPEN");
            order.price = price;
            order
        };
        let read = |app: &mut App, order: data::Order| {
            app.refresh.slots[Orders as usize].begin();
            app.on_event(AppEvent::Data(DataEvent::Orders(Ok(vec![order]))));
        };
        app.order_update(priced(100.0));
        read(&mut app, priced(100.0));
        app.order_update(priced(100.0));
        assert!(
            app.refresh.slots[Orders as usize].dirty.is_none(),
            "the read agrees, so this is a duplicate"
        );

        read(&mut app, priced(110.0));
        app.order_update(priced(100.0));
        assert!(app.refresh.slots[Orders as usize].dirty.is_some());
    }

    #[tokio::test]
    async fn repeated_refreshes_stay_under_the_request_limit_and_none_is_lost() {
        let server = httpmock::MockServer::start_async().await;
        let now = Instant::now();
        let mut app = app_at(&server, now, NOON);
        let mut started = 0;
        let mut pass = |app: &mut App, at, epoch| {
            app.refresh_at(at, epoch);
            let mut count = 0;
            for slot in app.refresh.slots.iter_mut().filter(|slot| slot.inflight()) {
                slot.complete(at, true);
                count += 1;
            }
            started += count;
            count
        };
        app.refresh.invalidate_all(now);
        let woke = NOON;
        assert_eq!(pass(&mut app, now, woke), ALL.len());
        app.ws_state = WsState::Reconnecting;
        app.on_event(AppEvent::Ws(TickerEvent::Connected));
        let at = Instant::now();
        assert_eq!(pass(&mut app, at, woke), 0, "the second round waits");
        let at = at + Duration::from_secs(1);
        assert_eq!(pass(&mut app, at, woke + 1), ALL.len());
        assert_eq!(pass(&mut app, at, woke + 1), 0);
        assert_eq!(started, 2 * ALL.len());
    }
}
