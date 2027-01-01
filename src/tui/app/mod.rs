#[cfg(test)]
mod perf;
#[cfg(test)]
mod regressions;
#[cfg(test)]
mod test_support;

mod alerts;
mod charts;
mod confirm_press;
mod dispatch;
mod events;
mod instrument_reload;
mod keys;
mod marketwatch;
mod modals;
mod mouse;
mod movers;
mod navigation;
mod notifications;
mod palette;
mod panes;
mod privacy;
mod recent_writes;
mod reconcile;
mod state;
mod subscriptions;
mod workspaces;

use crate::cli::StreamMode;
use crate::positions::{PositionGrouping, PositionGroups};
use crate::tui::bids;
use crate::tui::candles::{CandleRequests, CandleStore, SeriesKey};
#[cfg(test)]
use crate::tui::data::DataEvent;
use crate::tui::data::{
    self, Alert, AuctionHolding, ChartInterval, Funds, Gtt, Holding, MfHolding, Movers,
    MoversUniverse, Order, PositionsData, Profile,
};
use crate::tui::event::AppEvent;
use crate::tui::event::WsState;
use crate::tui::form::FormViewport;
use crate::tui::instruments::InstrumentStore;
use crate::tui::notes::Pad;
use crate::tui::pane_state::{self, ChartPane};
#[cfg(test)]
use crate::tui::pane_state::{ChartBinding, ChartId};
use crate::tui::price_trail::PriceTrails;
use crate::tui::settings;
use crate::tui::split::SplitRatios;
#[cfg(test)]
use crate::tui::ticket::TicketField;
use crate::tui::ui;
#[cfg(test)]
use crate::tui::workspace::Preset;
use crate::tui::workspace::{Divider, PaneId, WorkspaceId, Workspaces};
use charts::now_epoch;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
#[cfg(test)]
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use instrument_reload::InstrumentReload;
use kiteconnect::KiteConnect;
#[cfg(test)]
use kiteconnect::ticker::TickerEvent;
use kiteconnect::ticker::{KiteTicker, Tick};
#[cfg(test)]
use palette::build::exec_row;
use panes::alerts::alert_key;
use panes::cmp_desc;
use panes::holdings::holding_key;
use panes::positions::position_key;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::mem::Discriminant;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

#[cfg(test)]
pub use modals::alert::LevelFrom;
pub use modals::alert::{AlertFormFocus, AlertFormStage, AlertFormState};
pub use modals::ato::{AtoItemFocus, AtoItemFormState};
pub use modals::events::EventLogState;
pub use modals::order_detail::OrderDetailState;
pub use modals::picker::WorkspacePickerState;
pub use modals::products::{
    ORDER_TYPES, PRODUCTS, TTL_MINUTES, VALIDITIES, allowed_gtt_products, allowed_products,
    cycle_product, product_label_index, validity_label, validity_params,
};
pub use modals::search::SearchState;
pub use modals::theme::ThemePickerState;
pub use modals::{AlertHistoryState, Modal, SearchPurpose, TicketPrefs};
pub use notifications::{Toast, ToastLevel};
pub use palette::menu::MenuAction;
pub use palette::state::{ExecItem, PaletteAction, PaletteRow, PaletteState, RowIdentity};
pub use panes::alerts::AlertsSort;
pub use panes::gtt::GttSort;
pub use panes::holdings::HoldingsSort;
pub use panes::mf::MfSort;
pub use panes::orders::{OrdersSort, lists_only_open_orders};
pub use panes::positions::PositionsSort;
pub use panes::{Book, SortTarget};

pub const CHAIN_UNDERLYINGS: [&str; 6] = [
    "NIFTY",
    "BANKNIFTY",
    "FINNIFTY",
    "MIDCPNIFTY",
    "SENSEX",
    "BANKEX",
];
pub const FLASH_TTL: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ChartPanel {
    workspace: WorkspaceId,
    pane: PaneId,

    focused: PaneId,

    maximized: Option<PaneId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartTarget {
    pub exchange: String,
    pub tradingsymbol: String,
    pub instrument_token: u32,
    row_identity: String,
}

impl ChartTarget {
    pub fn label(&self) -> String {
        format!("{}:{}", self.exchange, self.tradingsymbol)
    }

    #[cfg(test)]
    pub fn for_test(exchange: &str, tradingsymbol: &str, instrument_token: u32) -> Self {
        Self {
            exchange: exchange.to_string(),
            tradingsymbol: tradingsymbol.to_string(),
            instrument_token,
            row_identity: format!("{exchange}:{tradingsymbol}:{instrument_token}"),
        }
    }

    #[cfg(test)]
    pub fn untokened_for_test(exchange: &str, tradingsymbol: &str) -> Self {
        Self {
            exchange: exchange.to_string(),
            tradingsymbol: tradingsymbol.to_string(),
            instrument_token: 0,
            row_identity: format!("{exchange}:{tradingsymbol}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Buy,
    Sell,
}

impl Side {
    pub fn label(self) -> &'static str {
        match self {
            Side::Buy => "BUY",
            Side::Sell => "SELL",
        }
    }

    /// Kite orders OCO legs by trigger level, lower first. A SELL's stop loss
    /// is the lower leg and a BUY's is the upper one.
    pub fn oco_stoploss_index(self) -> usize {
        match self {
            Side::Sell => 0,
            Side::Buy => 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SegmentClass {
    Equity,
    Fno,
    Commodity,
    Currency,
    Other(String),
}

pub fn segment_class(exchange: &str) -> SegmentClass {
    match exchange {
        "NSE" | "BSE" => SegmentClass::Equity,
        "NFO" | "BFO" => SegmentClass::Fno,

        "MCX" | "NCO" => SegmentClass::Commodity,
        "CDS" | "BCD" => SegmentClass::Currency,
        other => SegmentClass::Other(other.to_string()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartHover {
    pub token: u32,
    pub interval: ChartInterval,

    pub ts: String,

    pub window_ts: String,

    pub visible_n: usize,
}

#[derive(Debug, Clone, Copy)]
struct SplitDrag {
    split: Divider,
    span: ratatui::layout::Rect,

    origin: u16,
    moved: bool,
}

pub const SESSION_EXPIRED: &str = "access token expired";

#[expect(
    clippy::struct_excessive_bools,
    reason = "flags govern independent session, chart, fetch and action state"
)]
pub struct App {
    workspace: WorkspaceId,

    pub workspaces: Workspaces,

    account: String,

    chart_panel: Option<ChartPanel>,
    pub should_quit: bool,

    pub should_logout: bool,

    pub session_change: Option<crate::tui::event::SessionChange>,

    exit_notice: Option<String>,
    pub ws_state: WsState,

    pub ws_fatal: Option<String>,

    pub started_at: Instant,
    pub ticks: HashMap<u32, Tick>,
    stale_ltps: HashSet<u32>,
    /// Instruments whose last tick had only a price. Their other fields are older.
    price_only: HashSet<u32>,
    /// The last trade seen of a weekend session, for each exchange.
    weekend_trades: HashMap<String, u64>,
    /// When the ticker was last connected, if it dropped.
    ticker_lost_at: Option<Instant>,
    /// When the last polled price taken for each instrument was asked for.
    polled_at: HashMap<u32, Instant>,
    flash: HashMap<u32, (Instant, i8)>,
    pub price_trails: PriceTrails,

    pub watch: marketwatch::State,

    pub notes: Pad,

    #[cfg(test)]
    pub notes_path: Option<std::path::PathBuf>,
    pub ephemeral: bool,

    alerts: Option<Vec<Alert>>,

    alert_history: Option<AlertHistoryState>,

    alert_index: crate::tui::alerts::AlertIndex,

    pub movers: Option<Movers>,

    pub movers_preset: Option<String>,
    pub movers_universe: MoversUniverse,

    pub chart_maximized: bool,

    movers_load: movers::MoversLoad,

    /// Kite's presets, empty until they load.
    screener_presets: Vec<crate::app_api::screener::ScreenerPreset>,

    pub movers_failed: Option<String>,
    pub positions: Option<PositionsData>,
    positions_grouping: Option<PositionGrouping>,
    /// The groups of `positions.net`. Empty while the table is not grouped.
    pub(in crate::tui) position_groups: PositionGroups,
    /// Whether `U` hid the positions under their group headers.
    positions_groups_collapsed: bool,
    pub holdings: Option<Vec<Holding>>,
    pub holdings_error: Option<String>,
    /// Whether Portfolio Holdings lists only the MTF part of each holding.
    holdings_mtf: bool,

    pub auctions: Option<Vec<AuctionHolding>>,
    pub bids: bids::State,
    pub mf_holdings: Option<Vec<MfHolding>>,
    pub orders: Option<Vec<Order>>,
    pub gtts: Option<Vec<Gtt>>,
    /// The instrument token of each GTT whose symbol is in the instrument list, by GTT ID.
    gtt_tokens: HashMap<i64, u32>,
    pub margin_available: Option<f64>,
    pub update_available: Option<crate::app::release::Version>,

    pub funds: Option<Funds>,
    /// When `funds` was read, in Unix seconds.
    pub funds_read_at: Option<u64>,
    /// Whether the last refresh of `funds` failed.
    pub funds_failed: bool,

    pub profile: Option<Profile>,
    /// Whether the last read of `profile` failed, so none is in flight.
    profile_failed: bool,
    pub instruments: Option<Arc<InstrumentStore>>,
    /// Whether `instruments` is a saved list that stands in for today's. Its lot
    /// and tick sizes can be out of date, so no order is made from them.
    instruments_stand_in: bool,
    pub instruments_error: Option<String>,

    instrument_reload: InstrumentReload,

    pub chart_pane: ChartPane,

    default_product: Option<usize>,

    candles: CandleStore,

    pub circuits: HashMap<u32, Option<(f64, f64)>>,
    /// Instruments whose circuit limits are to be read again.
    circuits_old: HashSet<u32>,
    /// When every known limit was last marked as old.
    circuits_aged_at: Instant,
    circuits_inflight: HashSet<u32>,
    /// When the last circuit limits request started or failed.
    circuits_at: Option<Instant>,
    /// Failed circuit limits requests since the last reply.
    circuit_failures: u32,

    candle_requests: CandleRequests,

    /// Option legs with loaded candles, least recently charted first.
    recent_legs: Vec<SeriesKey>,
    /// Whether the last timer tick found the leg chart on screen.
    leg_visible: bool,

    pub splits: SplitRatios,

    drag_split: Option<SplitDrag>,

    #[cfg(test)]
    pub settings_path: Option<std::path::PathBuf>,

    /// The area the last frame gave the workspace; empty before the first one.
    pub workspace_body: Cell<ratatui::layout::Rect>,
    pub help_max_scroll: Cell<u16>,
    pub modals: Vec<Modal>,
    pub pending_action: bool,

    /// Changes sent to the account that have no result yet.
    writes_in_flight: usize,
    /// What the event being handled is about, for the messages it shows.
    toast_source: notifications::ToastSource,

    preview_seq: u64,
    /// The ticket of the new order that Kite has not answered yet.
    placed_ticket: Option<Box<crate::tui::ticket::TicketState>>,

    alert_request_seq: u64,

    order_history_seq: u64,

    last_postback_refresh: Option<Instant>,
    confirm_presses: confirm_press::ConfirmPresses,
    /// An order update arrived that no refresh has followed yet.
    postback_refresh_due: bool,
    /// The update can change Holdings too.
    postback_holdings_due: bool,
    /// When the shown answer for each book was asked for.
    books_asked_at: HashMap<Discriminant<data::DataEvent>, Instant>,

    pub hit: RefCell<ui::HitMap>,

    pub books: pane_state::Books,

    pub watch_pane: pane_state::WatchPane,
    /// When `[` or `]` last switched the watchlist.
    watch_cycled: Option<tokio::time::Instant>,
    /// When to read the open watchlist, while the switches come quickly.
    watch_read_due: Option<tokio::time::Instant>,

    pub bids_pane: pane_state::BidsPane,

    pub trading_chart: ChartPane,

    pub derivatives_chain: pane_state::ChainPane,
    pub(in crate::tui) option_oi_lots: bool,

    /// Whether the panes mask account figures.
    pub(in crate::tui) privacy: bool,

    pub derivatives_chart: ChartPane,

    pub derivatives_leg: ChartPane,

    pub funds_view: FormViewport,

    pub indices_view: FormViewport,

    pub movers_view: FormViewport,

    positions_gen: u64,
    orders_gen: u64,
    holdings_gen: u64,
    mf_gen: u64,
    gtts_gen: u64,
    alerts_gen: u64,
    pub(in crate::tui) alert_fetch_requests: std::sync::Arc<std::sync::atomic::AtomicU64>,
    alerts_applied: data::AlertListSequence,
    alert_writes: recent_writes::RecentWrites<String>,
    gtt_writes: recent_writes::RecentWrites<i64>,
    order_writes: recent_writes::RecentWrites<String>,
    toasts: VecDeque<Toast>,

    error_toasts: HashMap<String, Instant>,
    client: KiteConnect,
    pub(super) uuid: String,
    events_tx: mpsc::Sender<AppEvent>,
    pub(super) ticker: Option<KiteTicker>,
    last_subs: HashMap<u32, StreamMode>,

    ticket_prefs: HashMap<SegmentClass, TicketPrefs>,
    remember_fno_quantity: bool,
    fno_quantities: HashMap<String, i64>,
}

#[cfg(test)]
mod tests {
    use super::panes::alerts::alerts_order;
    use super::test_support::{H, W, char_key, render, server_alert, test_app};
    use super::{AlertsSort, KeyCode, KeyEvent, KeyModifiers, SegmentClass, segment_class, ui};

    #[test]
    fn a_palette_rebuild_drops_its_recorded_rows() {
        let mut app = test_app();
        app.on_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
        render(&app, W, H);
        assert!(
            app.hit.borrow().regions.iter().any(|region| matches!(
                region.action,
                ui::HitAction::Row {
                    list: ui::HitList::Palette,
                    ..
                }
            )),
            "the menu recorded its rows"
        );
        app.on_key(char_key('q'));
        assert!(
            !app.hit.borrow().regions.iter().any(|region| matches!(
                region.action,
                ui::HitAction::Row {
                    list: ui::HitList::Palette,
                    ..
                }
            )),
            "an edit replaced the rows, so their rectangles are stale"
        );
    }

    #[test]
    fn segment_class_groups_exchanges_correctly() {
        assert_eq!(segment_class("NSE"), SegmentClass::Equity);
        assert_eq!(segment_class("BSE"), SegmentClass::Equity);
        assert_eq!(segment_class("NFO"), SegmentClass::Fno);
        assert_eq!(segment_class("BFO"), SegmentClass::Fno);

        assert_eq!(segment_class("NCO"), SegmentClass::Commodity);
        assert_eq!(segment_class("MCX"), SegmentClass::Commodity);
        assert_eq!(segment_class("CDS"), SegmentClass::Currency);
        assert_eq!(segment_class("BCD"), SegmentClass::Currency);
        assert_eq!(
            segment_class("WEIRD"),
            SegmentClass::Other("WEIRD".to_string())
        );
    }

    #[test]
    fn the_symbol_sort_ignores_case() {
        let alerts = vec![
            server_alert("zeel", "NSE", ">=", 300.0),
            server_alert("INFY", "NSE", ">=", 110.0),
            server_alert("TCS", "NSE", ">=", 3000.0),
        ];
        assert_eq!(alerts_order(&alerts, AlertsSort::Symbol), vec![1, 2, 0]);
    }
}
