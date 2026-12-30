use crate::tui::form::FormViewport;
use crossterm::event::KeyCode;
use kiteconnect::OrderType;
pub(super) mod alert;
pub(super) mod alert_submit;
pub(super) mod ato;
pub(super) mod cancellation;
pub(super) mod confirm;
pub(super) mod conversion;
pub(super) mod events;
pub(super) mod notes;
pub(super) mod order_detail;
pub(super) mod picker;
pub(super) mod products;
pub(super) mod search;
pub(super) mod theme;
pub(super) mod ticket;
pub(super) mod ticket_seed;

use super::{
    AlertFormState, AtoItemFormState, EventLogState, OrderDetailState, PaletteState, SearchState,
    ThemePickerState, WorkspacePickerState,
};
use crate::tui::data::AlertTrigger;
use crate::tui::notes::NotesState;
use crate::tui::ticket::{ConfirmState, PositionConversionState, TicketState};

/// Selects `row` of a list that shows the text of its selected row in `detail`.
pub(super) fn select_with_detail(selected: &mut usize, detail: &FormViewport, row: usize) {
    if *selected != row {
        *selected = row;
        detail.scroll_to_top();
    }
}

/// The keys of such a list, whose last row is `last`.
fn key_list_with_detail(code: KeyCode, selected: &mut usize, detail: &FormViewport, last: usize) {
    let row = match code {
        KeyCode::Char('j') | KeyCode::Down => (*selected + 1).min(last),
        KeyCode::Char('k') | KeyCode::Up => selected.saturating_sub(1),
        KeyCode::Char('g') | KeyCode::Home => 0,
        KeyCode::Char('G') | KeyCode::End => last,
        KeyCode::PageUp => return detail.page(-1),
        KeyCode::PageDown => return detail.page(1),
        _ => return,
    };
    select_with_detail(selected, detail, row);
}

#[derive(Debug, Clone, Copy)]
pub struct TicketPrefs {
    pub product: usize,
    pub autoslice: bool,
    pub order_type: OrderType,
    pub validity: usize,

    pub validity_ttl: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SearchPurpose {
    #[default]
    AddToWatch,

    ChainUnderlying,

    NewAlert,

    AtoBasketItem,

    OpenChart,
}

#[derive(Debug)]
pub struct AlertHistoryState {
    pub uuid: String,

    pub request: crate::tui::data::AlertRequestId,

    pub label: String,

    pub triggers: Option<Result<Vec<AlertTrigger>, String>>,

    pub basket_len: Option<usize>,

    pub view: FormViewport,
}

#[derive(Debug)]
pub enum Modal {
    Help(u16),
    Search(SearchState),
    Palette(PaletteState),
    ThemePicker(ThemePickerState),

    WorkspacePicker(WorkspacePickerState),
    Ticket(Box<TicketState>),
    Confirm(Box<ConfirmState>),
    OrderDetail(Box<OrderDetailState>),

    PositionConvert(Box<PositionConversionState>),

    Alert(Box<AlertFormState>),

    AtoItem(Box<AtoItemFormState>),
    EventLog(EventLogState),

    Notes(NotesState),

    Funds(FormViewport),
}
