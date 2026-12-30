use crate::orders::{self, Existing, OrderField, OrderIssue};
use crate::tui::app::{
    ORDER_TYPES, PRODUCTS, SegmentClass, Side, TTL_MINUTES, TicketPrefs, VALIDITIES,
    allowed_gtt_products, allowed_products, cycle_product, product_label_index, segment_class,
    validity_label, validity_params,
};
use crate::tui::data::{CancelOrderTarget, Gtt, MarginPreview, Order, Position};
use crate::tui::form::{ControlIntent, FormIssue, FormViewport};
use crate::tui::pane_state::{HoldingKey, PositionKey};
use crate::tui::text_input::TextInput;
use crate::util::wire_value;
use crossterm::event::{KeyCode, KeyEvent};
use kiteconnect::{
    Exchange, GttParams, GttTrigger, GttTriggerParams, OrderParams, OrderType, Product,
    TransactionType, Validity, Variety,
};
use std::fmt::Write as _;

pub type TicketIssue = FormIssue<TicketField>;

pub type ConversionIssue = FormIssue<ConversionField>;

#[derive(Debug, Clone)]
pub struct ModifyTarget {
    pub parent_order_id: Option<String>,
    pub order_id: String,
    pub variety: String,
    pub quantity_editable: bool,
    pub seen: SeenOrder,
    pub order_type: OrderType,
    /// A modify cannot change these. The review shows them as unchanged.
    pub product: String,
    pub validity: String,
}

/// The order a ticket modifies, as it was when the ticket last looked.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SeenOrder {
    pub order_type: String,
    pub quantity: f64,
    pub price: f64,
    pub trigger_price: f64,
    pub filled: u64,
}

impl SeenOrder {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "Kite counts whole units, but sends them as f64"
    )]
    pub fn of(order: &Order) -> Self {
        Self {
            order_type: order.order_type.clone(),
            quantity: order.quantity,
            price: order.price,
            trigger_price: order.trigger_price,
            filled: order.filled_quantity as u64,
        }
    }

    /// The part a modify overwrites. Fills alone do not change it.
    pub fn terms(&self) -> String {
        let mut terms = format!("{} {}", self.quantity, self.order_type);
        if self.price > 0.0 {
            let _ = write!(terms, " @ {}", self.price);
        }
        if self.trigger_price > 0.0 {
            let _ = write!(terms, " trg {}", self.trigger_price);
        }
        terms
    }
}

/// The GTT a ticket modifies, as it was when the ticket last looked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GttTarget {
    pub id: i64,
    /// Every term a modify overwrites, from [`gtt_terms`].
    pub seen: String,
}

#[cfg(test)]
impl From<i64> for GttTarget {
    fn from(id: i64) -> Self {
        Self {
            id,
            seen: String::new(),
        }
    }
}

pub fn gtt_terms(gtt: &Gtt) -> String {
    let triggers = &gtt.condition.trigger_values;
    let legs: Vec<String> = gtt
        .orders
        .iter()
        .enumerate()
        .map(|(index, leg)| {
            let trigger = triggers.get(index).map_or(String::new(), f64::to_string);
            format!(
                "{} {} {} {} @ {} trg {trigger}",
                leg.transaction_type, leg.quantity, leg.product, leg.order_type, leg.price
            )
        })
        .collect();
    let mut terms = legs.join(" / ");
    if gtt.trigger_type.starts_with("trailing-") {
        let points: Vec<String> = gtt
            .condition
            .trailing_points
            .iter()
            .map(f64::to_string)
            .collect();
        let _ = write!(terms, ", trailing by {}", points.join(" / "));
    }
    terms
}

/// What a cover order replaces in a ticket, to bring back when it leaves `co`.
#[derive(Debug, Clone)]
pub struct BeforeCover {
    /// Whether someone picked the order type of the cover order.
    type_picked: bool,
    order_type: OrderType,
    trigger: TextInput,
    market_protection: bool,
    product: usize,
    validity: usize,
    autoslice: bool,
}

/// What a ticket closes, with the quantity it had when the ticket last looked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClosingRow {
    /// A short position has a negative quantity.
    Position {
        key: PositionKey,
        quantity: i64,
    },
    /// CNC sells the free part and MTF the other one.
    Holding {
        key: HoldingKey,
        free: i64,
        /// CNC can sell these too, when someone asks for them.
        pledged: i64,
        mtf: i64,
    },
    Auction {
        number: String,
        quantity: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Closing {
    pub row: ClosingRow,
    /// The side that closes it. The other one adds to it.
    pub side: Side,
}

const TICKET_VARIETIES: [&str; 3] = ["regular", "iceberg", "co"];

pub fn ticket_varieties(exchange: &str) -> &'static [&'static str] {
    if exchange == "NSE" {
        &TICKET_VARIETIES
    } else if wire_value(exchange).is_ok_and(|exchange| !orders::takes_iceberg(exchange)) {
        &TICKET_VARIETIES[..1]
    } else {
        &TICKET_VARIETIES[..2]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TicketKind {
    Regular,
    Gtt { modify: Option<GttTarget> },
    Auction { auction_number: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PositionType {
    Day,
    Overnight,
}

impl PositionType {
    pub fn label(self) -> &'static str {
        match self {
            Self::Day => "DAY",
            Self::Overnight => "OVERNIGHT",
        }
    }

    fn wire(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Overnight => "overnight",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PositionConversionChoice {
    pub position_type: PositionType,
    pub signed_quantity: i64,
}

fn position_conversion_choices(position: &Position) -> Vec<PositionConversionChoice> {
    let day_quantity = position.day_buy_quantity - position.day_sell_quantity;
    [
        (PositionType::Day, day_quantity),
        (PositionType::Overnight, position.overnight_quantity),
    ]
    .into_iter()
    .filter_map(|(position_type, signed_quantity)| {
        (signed_quantity != 0).then_some(PositionConversionChoice {
            position_type,
            signed_quantity,
        })
    })
    .collect()
}

fn conversion_target(old_product: &str, exchange: &str) -> &'static str {
    if matches!(old_product, "CNC" | "NRML") {
        "MIS"
    } else if matches!(exchange, "NSE" | "BSE") {
        "CNC"
    } else {
        "NRML"
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConversionField {
    Bucket,
    Quantity,
}

impl ConversionField {
    pub const ALL: [Self; 2] = [Self::Bucket, Self::Quantity];
}

#[derive(Debug)]
pub struct PositionConversionState {
    pub exchange: String,
    pub tradingsymbol: String,
    pub old_product: String,
    pub choices: Vec<PositionConversionChoice>,
    pub selected: usize,
    pub qty: TextInput,
    pub focus: ConversionField,
    pub lot_size: u32,
    pub issue: Option<ConversionIssue>,
    pub viewport: FormViewport,
}

impl PositionConversionState {
    pub fn new(position: &Position, lot_size: u32) -> Option<Self> {
        if matches!(position.product.as_str(), "CO" | "BO") {
            return None;
        }
        let choices = position_conversion_choices(position);
        let qty = choices.first()?.signed_quantity.unsigned_abs().to_string();
        Some(Self {
            exchange: position.exchange.clone(),
            tradingsymbol: position.tradingsymbol.clone(),
            old_product: position.product.clone(),
            choices,
            selected: 0,
            qty: qty.into(),
            focus: ConversionField::Bucket,
            lot_size: lot_size.max(1),
            issue: None,
            viewport: FormViewport::default(),
        })
    }

    pub fn choice(&self) -> Option<PositionConversionChoice> {
        self.choices.get(self.selected).copied()
    }

    pub fn focused_number(&mut self) -> Option<(&mut TextInput, NumberEdit)> {
        (self.focus == ConversionField::Quantity)
            .then_some((&mut self.qty, edit_quantity as NumberEdit))
    }

    pub fn new_product(&self) -> &'static str {
        conversion_target(&self.old_product, &self.exchange)
    }

    pub fn move_focus(&mut self, delta: isize) {
        let index = ConversionField::ALL
            .iter()
            .position(|field| *field == self.focus)
            .unwrap_or(0)
            .cast_signed();
        self.focus = ConversionField::ALL
            [(index + delta).rem_euclid(ConversionField::ALL.len().cast_signed()) as usize];
        self.viewport.request_reveal();
    }

    pub fn select(&mut self, field: ConversionField, intent: ControlIntent) {
        self.focus = field;
        self.viewport.request_reveal();
        self.clear_issue(field);
        if field != ConversionField::Bucket || self.choices.is_empty() {
            return;
        }
        let Some(next) = intent.pick(self.selected, self.choices.len()) else {
            return;
        };
        self.selected = next;
        if let Some(choice) = self.choice() {
            self.qty = choice.signed_quantity.unsigned_abs().to_string().into();
        }
        self.clear_issue(ConversionField::Quantity);
    }

    pub fn clear_issue(&mut self, field: ConversionField) {
        if self
            .issue
            .as_ref()
            .is_some_and(|issue| issue.field == Some(field))
        {
            self.issue = None;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TicketField {
    Quantity,
    Side,
    OrderType,
    Price,
    Trigger,
    Product,
    GttType,
    Validity,
    TtlMinutes,
    Autoslice,
    Variety,
    Protection,
    Legs,
    Trailing,
    TrailPoints,
    TargetQuantity,
    TargetPrice,
    TargetTrigger,
}

impl TicketField {
    pub fn is_choice(self) -> bool {
        matches!(
            self,
            Self::Side
                | Self::OrderType
                | Self::Product
                | Self::GttType
                | Self::Validity
                | Self::TtlMinutes
                | Self::Autoslice
                | Self::Variety
                | Self::Protection
                | Self::Trailing
        )
    }

    fn controls(self, other: TicketField) -> bool {
        match self {
            Self::OrderType => matches!(other, Self::Price | Self::Trigger | Self::Protection),
            Self::Validity => other == Self::TtlMinutes,
            Self::Variety => matches!(other, Self::Legs | Self::Product | Self::Trigger),
            Self::GttType => matches!(
                other,
                Self::TargetQuantity | Self::TargetPrice | Self::TargetTrigger
            ),
            Self::Side => matches!(other, Self::GttType | Self::Trailing | Self::TrailPoints),
            Self::Trailing => other == Self::TrailPoints,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct GttSeed {
    pub ltp: Option<f64>,
    pub percent: f64,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "independent order options can be combined"
)]
#[derive(Debug)]
pub struct TicketState {
    pub side: Side,
    pub exchange: String,
    pub tradingsymbol: String,
    pub instrument_token: u32,
    pub modify: Option<ModifyTarget>,
    pub kind: TicketKind,
    pub qty: TextInput,
    pub price: TextInput,
    pub trigger: TextInput,
    /// Only an untouched suggestion follows its trigger when switching to OCO.
    pub gtt_price_is_default: bool,
    pub gtt_oco: bool,
    /// Whether the single GTT's own leg is the target of the OCO, not its stop loss.
    pub gtt_single_is_target: bool,
    pub gtt_trailing: bool,
    pub trailing_points: TextInput,
    pub trigger2: TextInput,
    pub price2: TextInput,
    pub qty2: TextInput,
    pub order_type: OrderType,
    pub product: usize,
    pub validity: usize,
    pub validity_ttl: usize,
    pub focus: TicketField,
    pub issue: Option<TicketIssue>,
    pub viewport: FormViewport,
    pub tick_size: f64,
    pub lot_size: u32,
    pub freeze_quantity: Option<u32>,
    pub max_order_quantity: Option<u32>,
    pub autoslice: bool,
    pub market_protection: bool,
    pub variety: usize,
    pub before_cover: Option<BeforeCover>,
    pub iceberg_legs: TextInput,
    /// Where the sent quantity is kept, when it should be.
    pub fno_quantity_key: Option<String>,
    pub closing: Option<Closing>,
}

impl TicketState {
    pub fn effective_autoslice(&self) -> bool {
        if self.is_gtt()
            || self.is_auction()
            || self.modify.is_some()
            || matches!(self.active_variety(), "iceberg" | "co")
        {
            return false;
        }
        self.autoslice || self.autoslice_forced()
    }

    pub fn autoslice_forced(&self) -> bool {
        if self.is_gtt()
            || self.is_auction()
            || self.modify.is_some()
            || matches!(self.active_variety(), "iceberg" | "co")
        {
            return false;
        }
        let qty: u64 = self.qty.parse().unwrap_or(0);
        self.freeze_quantity.is_some_and(|fz| qty > u64::from(fz))
    }

    pub fn label(&self) -> String {
        format!("{}:{}", self.exchange, self.tradingsymbol)
    }

    pub fn is_gtt(&self) -> bool {
        matches!(&self.kind, TicketKind::Gtt { .. })
    }

    pub fn is_auction(&self) -> bool {
        matches!(&self.kind, TicketKind::Auction { .. })
    }

    pub fn variety_is_iceberg(&self) -> bool {
        !self.is_gtt()
            && !self.is_auction()
            && self.modify.is_none()
            && TICKET_VARIETIES[self.variety] == "iceberg"
    }

    pub fn variety_is_co(&self) -> bool {
        !self.is_gtt() && !self.is_auction() && self.active_variety() == "co"
    }

    pub fn active_variety(&self) -> &str {
        if self.is_auction() {
            return "auction";
        }
        self.modify
            .as_ref()
            .map_or(TICKET_VARIETIES[self.variety], |target| {
                target.variety.as_str()
            })
    }

    pub fn quantity_editable(&self) -> bool {
        self.modify
            .as_ref()
            .is_none_or(|target| target.quantity_editable)
    }

    pub(in crate::tui) fn market_protection_enabled(&self) -> bool {
        !self.is_gtt()
            && !self.is_auction()
            && orders::needs_protection(self.order_type)
            // An order that keeps its type keeps its protection.
            && self
                .modify
                .as_ref()
                .is_none_or(|target| target.order_type != self.order_type)
    }

    fn offers_closing_auction(&self) -> bool {
        let (Ok(exchange), Ok(variety)) = (
            wire_value(&self.exchange),
            wire_value(self.active_variety()),
        ) else {
            return false;
        };
        self.market_protection_enabled()
            && orders::may_omit_protection(exchange, variety, self.order_type)
    }

    /// The products to choose from. An existing order or GTT keeps its own.
    pub fn product_choices(&self) -> &'static [&'static str] {
        if self.modify.is_some() || matches!(self.kind, TicketKind::Gtt { modify: Some(_) }) {
            &[]
        } else if self.is_gtt() {
            allowed_gtt_products(&self.exchange)
        } else {
            allowed_products(&self.exchange)
        }
    }

    pub fn visible_fields(&self) -> Vec<TicketField> {
        use TicketField as F;
        if self.is_auction() {
            return vec![F::Quantity, F::Price];
        }
        if self.is_gtt() {
            let mut fields = Vec::new();
            if !self.gtt_oco {
                fields.push(F::Quantity);
            }
            fields.extend([F::Side, F::GttType]);
            if self.product_choices().len() > 1 {
                fields.push(F::Product);
            }
            if self.gtt_oco {
                fields.push(F::Quantity);
            }
            fields.extend([F::Price, F::Trigger]);
            if self.gtt_oco {
                fields.extend([F::TargetQuantity, F::TargetPrice, F::TargetTrigger]);
            }
            if self.side == Side::Sell {
                fields.push(F::Trailing);
                if self.gtt_trailing {
                    fields.push(F::TrailPoints);
                }
            }
            return fields;
        }
        let order_type = self.order_type;
        let co = self.variety_is_co();
        let mut fields = Vec::new();
        if self.quantity_editable() {
            fields.push(F::Quantity);
        }
        if !(co && self.modify.is_some()) {
            fields.push(F::OrderType);
        }
        if matches!(order_type, OrderType::Limit | OrderType::Sl) {
            fields.push(F::Price);
        }
        if (co && self.modify.is_none()) || matches!(order_type, OrderType::Sl | OrderType::SlM) {
            fields.push(F::Trigger);
        }
        if self.modify.is_some() {
            if self.offers_closing_auction() {
                fields.push(F::Protection);
            }
            return fields;
        }
        if !co {
            fields.push(F::Product);
            fields.push(F::Validity);
            if self.validity == 2 {
                fields.push(F::TtlMinutes);
            }
            if !self.autoslice_forced() && !self.variety_is_iceberg() {
                fields.push(F::Autoslice);
            }
        }
        if self.offers_closing_auction() {
            fields.push(F::Protection);
        }
        fields.push(F::Variety);
        if self.variety_is_iceberg() {
            fields.push(F::Legs);
        }
        fields
    }

    pub fn focused(&self) -> TicketField {
        let fields = self.visible_fields();
        if fields.contains(&self.focus) {
            self.focus
        } else {
            fields.first().copied().unwrap_or(self.focus)
        }
    }

    pub fn move_focus(&mut self, delta: isize) {
        let fields = self.visible_fields();
        if fields.is_empty() {
            return;
        }
        let current = fields
            .iter()
            .position(|field| *field == self.focus)
            .unwrap_or(0)
            .cast_signed();
        self.focus = fields[(current + delta).rem_euclid(fields.len().cast_signed()) as usize];
        self.viewport.request_reveal();
    }

    pub fn focus_field(&mut self, field: TicketField) {
        if self.visible_fields().contains(&field) {
            self.focus = field;
            self.viewport.request_reveal();
        }
    }

    pub fn show_issue(&mut self, issue: TicketIssue) {
        if let Some(field) = issue.field {
            self.focus_field(field);
        } else {
            // It is about the whole ticket, so it follows the last row.
            self.viewport.scroll_to_end();
        }
        self.issue = Some(issue);
    }

    pub fn clear_issue(&mut self, field: TicketField) {
        if self.issue.as_ref().is_some_and(|issue| {
            issue
                .field
                .is_some_and(|failed| failed == field || field.controls(failed))
        }) {
            self.issue = None;
        }
    }

    pub fn select(&mut self, field: TicketField, intent: ControlIntent, seed: GttSeed) {
        self.focus_field(field);
        if field.is_choice() {
            self.clear_issue(field);
        }
        match field {
            TicketField::OrderType => self.select_order_type(intent),
            TicketField::Product => self.select_product(intent),
            TicketField::Validity => {
                if let Some(next) = intent.pick(self.validity, VALIDITIES.len()) {
                    self.validity = next;
                }
            }
            TicketField::TtlMinutes => {
                if let Some(next) = intent.pick(self.validity_ttl, TTL_MINUTES.len()) {
                    self.validity_ttl = next;
                }
            }
            TicketField::Autoslice => {
                if let Some(next) = intent.pick(usize::from(self.autoslice), 2) {
                    self.autoslice = next == 1;
                }
            }
            TicketField::Protection => {
                if self.offers_closing_auction()
                    && let Some(next) = intent.pick(usize::from(self.market_protection), 2)
                {
                    self.market_protection = next == 1;
                }
            }
            TicketField::Variety => self.select_variety(intent),
            TicketField::Side => self.select_side(intent),
            TicketField::GttType => self.select_gtt_type(intent, seed),
            TicketField::Trailing => self.select_trailing(intent),
            TicketField::Quantity
            | TicketField::Price
            | TicketField::Trigger
            | TicketField::Legs
            | TicketField::TrailPoints
            | TicketField::TargetQuantity
            | TicketField::TargetPrice
            | TicketField::TargetTrigger => {}
        }
        if !self.visible_fields().contains(&self.focus) {
            self.focus = field;
        }
    }

    fn select_order_type(&mut self, intent: ControlIntent) {
        let count = if self.variety_is_co() && self.modify.is_none() {
            2
        } else {
            ORDER_TYPES.len()
        };
        let Some(next) = intent.pick(
            ORDER_TYPES
                .iter()
                .position(|t| *t == self.order_type)
                .unwrap_or(0),
            count,
        ) else {
            return;
        };
        if let Some(before) = &mut self.before_cover {
            before.type_picked = true;
        }
        self.order_type = ORDER_TYPES[next];
        self.market_protection = self.market_protection_enabled();
        self.clear_issue(TicketField::OrderType);
    }

    fn select_product(&mut self, intent: ControlIntent) {
        let allowed = self.product_choices();
        if allowed.is_empty() {
            return;
        }
        match intent {
            ControlIntent::Focus => {}
            ControlIntent::Option(index) => {
                if let Some(label) = allowed.get(index) {
                    self.product = product_label_index(label);
                }
            }
            ControlIntent::Previous => self.product = cycle_product(self.product, allowed, -1),
            ControlIntent::Next => self.product = cycle_product(self.product, allowed, 1),
        }
    }

    fn select_variety(&mut self, intent: ControlIntent) {
        let varieties = ticket_varieties(&self.exchange);
        let Some(next) = intent.pick(self.variety, varieties.len()) else {
            return;
        };
        let was_co = self.variety_is_co();
        self.variety = next;
        self.issue = None;
        match (was_co, self.variety_is_co()) {
            (false, true) => self.enter_cover(),
            (true, false) => self.leave_cover(),
            _ => {}
        }
    }

    /// A cover order is an intraday `MARKET` or `LIMIT` order for the day.
    fn enter_cover(&mut self) {
        self.before_cover = Some(BeforeCover {
            type_picked: false,
            order_type: self.order_type,
            trigger: self.trigger.clone(),
            market_protection: self.market_protection,
            product: self.product,
            validity: self.validity,
            autoslice: self.autoslice,
        });
        if self.order_type != OrderType::Market {
            self.order_type = OrderType::Limit;
        }
        self.product = product_label_index("MIS");
        self.validity = 0;
        self.autoslice = false;
    }

    /// Brings back what the cover order replaced. An order type picked in the
    /// cover order stays. Its trigger never does: it is the cover's stop loss.
    fn leave_cover(&mut self) {
        let Some(before) = self.before_cover.take() else {
            return;
        };
        if !before.type_picked {
            self.order_type = before.order_type;
            self.market_protection = before.market_protection;
        }
        self.trigger = before.trigger;
        self.product = before.product;
        self.validity = before.validity;
        self.autoslice = before.autoslice;
    }

    /// What the next new ticket starts with. A cover order forces its product,
    /// validity and autoslice, so those come from before it.
    fn prefs(&self) -> TicketPrefs {
        let before = self.before_cover.as_ref();
        let order_type = before
            .filter(|before| !before.type_picked)
            .map_or(self.order_type, |before| before.order_type);
        TicketPrefs {
            product: before.map_or(self.product, |before| before.product),
            autoslice: before.map_or(self.autoslice, |before| before.autoslice),
            order_type: match order_type {
                OrderType::Sl | OrderType::SlM => OrderType::Limit,
                order_type => order_type,
            },
            validity: before.map_or(self.validity, |before| before.validity),
            validity_ttl: self.validity_ttl,
        }
    }

    fn select_side(&mut self, intent: ControlIntent) {
        let current = usize::from(self.side == Side::Sell);
        let Some(next) = intent.pick(current, 2) else {
            return;
        };
        let side = if next == 1 { Side::Sell } else { Side::Buy };
        if self.gtt_oco && side != self.side {
            self.swap_gtt_legs();
            self.gtt_single_is_target = !self.gtt_single_is_target;
            self.gtt_price_is_default = false;
        }
        self.side = side;
        if self.side == Side::Buy {
            self.gtt_trailing = false;
        }
    }

    /// Swaps the stop loss and the target. A single GTT has only the first.
    fn swap_gtt_legs(&mut self) {
        std::mem::swap(&mut self.trigger, &mut self.trigger2);
        std::mem::swap(&mut self.price, &mut self.price2);
        std::mem::swap(&mut self.qty, &mut self.qty2);
        self.issue = None;
    }

    /// The trigger, limit and quantity of the stop loss or the target.
    fn gtt_leg(&mut self, target: bool) -> [&mut TextInput; 3] {
        if target {
            [&mut self.trigger2, &mut self.price2, &mut self.qty2]
        } else {
            [&mut self.trigger, &mut self.price, &mut self.qty]
        }
    }

    /// An OCO keeps the single leg and suggests the other one. A leg is suggested
    /// whole, so a field someone cleared stays empty and the review refuses it.
    fn select_gtt_type(&mut self, intent: ControlIntent, seed: GttSeed) {
        let Some(next) = intent.pick(usize::from(self.gtt_oco), 2) else {
            return;
        };
        let was_oco = std::mem::replace(&mut self.gtt_oco, next == 1);
        if was_oco != self.gtt_oco && self.gtt_single_is_target {
            self.swap_gtt_legs();
        }
        if !self.gtt_oco {
            return;
        }
        let single_qty = self.gtt_leg(self.gtt_single_is_target)[2].to_string();
        let [trigger, price, qty] = self.gtt_leg(!self.gtt_single_is_target);
        let unset = trigger.trim().is_empty() && price.trim().is_empty();
        if was_oco && !unset {
            return;
        }
        if !was_oco && unset && qty.trim().is_empty() {
            *qty = single_qty.into();
        }
        let Some(ltp) = seed.ltp else { return };
        let below = self.side == Side::Sell;
        let is_target = |trigger: f64| {
            if below {
                trigger >= ltp
            } else {
                trigger <= ltp
            }
        };
        if let Ok(trigger) = self.gtt_leg(self.gtt_single_is_target)[0].parse::<f64>()
            && is_target(trigger) != self.gtt_single_is_target
        {
            self.swap_gtt_legs();
            self.gtt_single_is_target = !self.gtt_single_is_target;
        }
        let tick_size = self.tick_size;
        let suggest = |target: bool| {
            let percent = if target == below {
                seed.percent
            } else {
                -seed.percent
            };
            gtt_seed_trigger(ltp, percent, tick_size).unwrap_or_default()
        };
        let single = self.gtt_single_is_target;
        if std::mem::take(&mut self.gtt_price_is_default) {
            let [trigger, price, _] = self.gtt_leg(single);
            if trigger.trim().is_empty() {
                *trigger = suggest(single).into();
            }
            *price = trigger.to_string().into();
        }
        let other = !single;
        let [trigger, price, _] = self.gtt_leg(other);
        // It can be left from an earlier OCO, before the single leg moved.
        let misplaced = trigger
            .parse::<f64>()
            .is_ok_and(|trigger| is_target(trigger) != other);
        if misplaced || (trigger.trim().is_empty() && price.trim().is_empty()) {
            *trigger = suggest(other).into();
            *price = trigger.to_string().into();
        }
    }

    /// The text of a number field, and how a key changes it.
    fn number_mut(&mut self, field: TicketField) -> Option<(&mut TextInput, NumberEdit)> {
        Some(match field {
            TicketField::Quantity => (&mut self.qty, edit_quantity),
            TicketField::TargetQuantity => (&mut self.qty2, edit_quantity),
            TicketField::Legs => (&mut self.iceberg_legs, edit_legs),
            TicketField::Price => (&mut self.price, edit_numeric),
            TicketField::Trigger => (&mut self.trigger, edit_numeric),
            TicketField::TargetPrice => (&mut self.price2, edit_numeric),
            TicketField::TargetTrigger => (&mut self.trigger2, edit_numeric),
            TicketField::TrailPoints => (&mut self.trailing_points, edit_numeric),
            _ => return None,
        })
    }

    pub fn focused_number(&mut self) -> Option<(&mut TextInput, NumberEdit)> {
        self.number_mut(self.focused())
    }

    pub fn edit(&mut self, field: TicketField, key: KeyEvent) {
        let Some((input, edit)) = self.number_mut(field) else {
            return;
        };
        if edit(input, key) {
            if field == TicketField::Price {
                self.gtt_price_is_default = false;
            }
            self.clear_issue(field);
        }
        self.viewport.request_reveal();
    }

    pub fn step(&mut self, field: TicketField, dir: i8, ltp: f64) {
        let tick = self.tick_size;
        let lot = self.lot_size;
        match field {
            TicketField::Price => {
                self.price = step_price(&self.price, tick, dir, ltp).into();
                self.gtt_price_is_default = false;
            }
            TicketField::Quantity => self.qty = step_qty(&self.qty, lot, dir).into(),
            TicketField::TargetQuantity => self.qty2 = step_qty(&self.qty2, lot, dir).into(),
            TicketField::Legs => self.iceberg_legs = step_legs(&self.iceberg_legs, dir).into(),
            TicketField::TtlMinutes => {
                self.validity_ttl = (self.validity_ttl.cast_signed() + isize::from(dir))
                    .rem_euclid(TTL_MINUTES.len().cast_signed())
                    as usize;
            }
            TicketField::TrailPoints => {
                self.trailing_points = step_price(&self.trailing_points, tick, dir, tick).into();
            }
            _ => match self.number_mut(field) {
                Some((input, _)) => *input = step_price(input, tick, dir, ltp).into(),
                None => return,
            },
        }
        self.clear_issue(field);
        self.viewport.request_reveal();
    }

    fn select_trailing(&mut self, intent: ControlIntent) {
        if self.side != Side::Sell {
            return;
        }
        let Some(next) = intent.pick(usize::from(self.gtt_trailing), 2) else {
            return;
        };
        self.gtt_trailing = next == 1;
        if self.gtt_trailing && self.trailing_points.is_empty() {
            self.trailing_points = "2.00".into();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmEffect {
    Logout,
    Local,
    KiteRequest,
}

#[derive(Debug)]
pub enum PendingAction {
    Logout,
    DiscardAlertDraft,
    SetAlertStatus {
        uuid: String,
        label: String,
        status: kiteconnect::AlertStatus,
        alert_type: kiteconnect::AlertType,
    },
    Place {
        variety: Variety,
        params: Box<OrderParams>,
    },
    Modify {
        variety: Variety,
        order_id: String,
        parent_order_id: Option<String>,
        params: Box<OrderParams>,
    },
    ConvertPosition {
        form: Vec<(String, String)>,
    },
    AuthoriseHoldings,
    CancelOrders {
        targets: Vec<CancelOrderTarget>,
    },
    DeleteGtt {
        trigger_id: i64,
    },
    DeleteGtts {
        trigger_ids: Vec<i64>,
    },
    PlaceGtt {
        params: Box<GttParams>,
    },
    ModifyGtt {
        trigger_id: i64,
        params: Box<GttParams>,
    },
    DeleteAlert {
        uuid: String,
        label: String,
    },
    DeleteAlerts {
        uuids: Vec<String>,
    },
    DeleteNote {
        id: u64,
        label: String,
    },
    DeleteWatchlist {
        watch: String,
        name: String,
    },
    DeleteWorkspace {
        slot: crate::tui::workspace::Slot,
        name: String,
    },
}

impl PendingAction {
    pub fn effect(&self) -> ConfirmEffect {
        match self {
            Self::Logout => ConfirmEffect::Logout,
            Self::DeleteNote { .. } | Self::DeleteWorkspace { .. } | Self::DiscardAlertDraft => {
                ConfirmEffect::Local
            }
            Self::Place { .. }
            | Self::Modify { .. }
            | Self::ConvertPosition { .. }
            | Self::AuthoriseHoldings
            | Self::CancelOrders { .. }
            | Self::DeleteGtt { .. }
            | Self::DeleteGtts { .. }
            | Self::PlaceGtt { .. }
            | Self::ModifyGtt { .. }
            | Self::DeleteAlert { .. }
            | Self::DeleteAlerts { .. }
            | Self::SetAlertStatus { .. }
            | Self::DeleteWatchlist { .. } => ConfirmEffect::KiteRequest,
        }
    }
}

#[derive(Debug)]
pub struct ConfirmState {
    pub title: String,
    pub lines: Vec<(String, String)>,
    pub action: PendingAction,
    pub preview_request: Option<serde_json::Value>,
    pub preview_seq: Option<u64>,
    pub margin: Option<Result<MarginPreview, String>>,
    pub ticket_prefs: Option<(SegmentClass, TicketPrefs)>,
    pub fno_quantity: Option<(String, i64)>,
    pub viewport: FormViewport,
}

impl ConfirmState {
    pub(crate) fn plain(
        title: String,
        lines: Vec<(String, String)>,
        action: PendingAction,
    ) -> Self {
        Self {
            title,
            lines,
            action,
            preview_request: None,
            preview_seq: None,
            margin: None,
            ticket_prefs: None,
            fno_quantity: None,
            viewport: FormViewport::default(),
        }
    }
}

/// Takes a key that edits a number field or moves its cursor. It ignores a character
/// that the field does not take there. Says whether the text changed.
pub type NumberEdit = fn(&mut TextInput, KeyEvent) -> bool;

/// The keys that enter pasted text into an empty number field, or `None` when
/// the field cannot take all of it. Dropping the rest would enter another number.
pub fn pasted_number(edit: NumberEdit, text: &str) -> Option<String> {
    let number = plain_number(text)?;
    let mut entered = TextInput::default();
    for digit in number.chars() {
        edit(&mut entered, KeyCode::Char(digit).into());
    }
    // A quantity drops its leading zeros.
    (entered.trim_start_matches('0') == number.trim_start_matches('0')).then_some(number)
}

/// A number without its rupee sign and grouping commas, such as `₹1,00,000.50`.
fn plain_number(text: &str) -> Option<String> {
    let text = text.trim();
    let (sign, text) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text.strip_prefix('+').unwrap_or(text)),
    };
    let text = ["₹", "Rs.", "Rs"]
        .iter()
        .find_map(|sign| text.strip_prefix(sign))
        .unwrap_or(text)
        .trim_start();
    let (whole, fraction) = text
        .split_once('.')
        .map_or((text, None), |(whole, fraction)| (whole, Some(fraction)));
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    let groups: Vec<&str> = whole.split(',').collect();
    let grouped = match groups.as_slice() {
        [first, middle @ .., last] => {
            (1..=3).contains(&first.len())
                && middle.iter().all(|group| matches!(group.len(), 2 | 3))
                && last.len() == 3
        }
        _ => true,
    };
    if !grouped
        || !groups.iter().all(|group| digits(group))
        || !digits(fraction.unwrap_or_default())
        || (whole.is_empty() && fraction.unwrap_or_default().is_empty())
    {
        return None;
    }
    let point = if fraction.is_some() { "." } else { "" };
    Some(format!(
        "{sign}{}{point}{}",
        groups.concat(),
        fraction.unwrap_or_default()
    ))
}

/// Edits the text, unless that types a character it does not take. A character can
/// always be removed, so no text gets stuck.
fn edit_number(input: &mut TextInput, key: KeyEvent, takes: fn(&str) -> bool) -> bool {
    let mut next = input.clone();
    let changed = next.key(key);
    if matches!(key.code, KeyCode::Char(_)) && !takes(&next) {
        return false;
    }
    *input = next;
    changed
}

fn is_digits(text: &str) -> bool {
    text.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_unsigned(text: &str) -> bool {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    is_digits(whole) && is_digits(fraction)
}

pub fn edit_numeric(input: &mut TextInput, key: KeyEvent) -> bool {
    edit_number(input, key, is_unsigned)
}

pub fn edit_signed_numeric(input: &mut TextInput, key: KeyEvent) -> bool {
    edit_number(input, key, |text| {
        is_unsigned(text.strip_prefix('-').unwrap_or(text))
    })
}

const MAX_QTY_DIGITS: usize = 10;

/// Typing drops the zeros before the cursor, but not those after it. They are the
/// rest of a number whose first digits are being replaced.
pub fn edit_quantity(input: &mut TextInput, key: KeyEvent) -> bool {
    let mut next = input.clone();
    if next.key(key) && matches!(key.code, KeyCode::Char(_)) {
        next.trim_start('0');
        if !is_digits(&next) || next.len() > MAX_QTY_DIGITS || next.parse::<u32>().is_err() {
            return false;
        }
    }
    let changed = *next != **input;
    *input = next;
    changed
}

fn edit_legs(input: &mut TextInput, key: KeyEvent) -> bool {
    edit_number(input, key, |text| is_digits(text) && text.len() <= 2)
}

pub fn seed_qty(qty: i64, lot_size: u32) -> String {
    if qty > 0 {
        qty.to_string()
    } else {
        lot_size.max(1).to_string()
    }
}

fn step_qty(current: &str, lot: u32, dir: i8) -> String {
    let lot = lot.max(1);
    let trimmed = current.trim();
    let next = match trimmed.parse::<u32>() {
        Ok(qty) if dir >= 0 => qty.saturating_add(lot),
        Ok(qty) => qty.saturating_sub(lot).max(lot),
        Err(_) if !trimmed.is_empty() && trimmed.bytes().all(|b| b.is_ascii_digit()) => {
            if dir >= 0 {
                u32::MAX
            } else {
                u32::MAX.saturating_sub(lot).max(lot)
            }
        }
        Err(_) => lot,
    };
    next.to_string()
}

pub fn step_price(current: &str, tick: f64, dir: i8, fallback: f64) -> String {
    let tick = if tick > 0.0 { tick } else { 0.05 };
    let value = match current.trim().parse::<f64>() {
        Ok(v) => {
            let snapped = (v / tick).round() * tick;
            (snapped + f64::from(dir) * tick).max(0.0)
        }
        Err(_) if fallback > 0.0 => ((fallback / tick).round() * tick).max(0.0),
        Err(_) => (f64::from(dir) * tick).max(0.0),
    };
    tick_price(value, tick)
}

pub fn tick_price(price: f64, tick: f64) -> String {
    let tick = if tick > 0.0 { tick } else { 0.05 };
    let decimals = (0_usize..=8)
        .find(|decimals| {
            let scale = 10_f64.powi(i32::try_from(*decimals).expect("bounded TUI value fits i32"));
            ((tick * scale).round() - tick * scale).abs() < 1e-9
        })
        .unwrap_or(8)
        .max(2);
    format!("{price:.decimals$}")
}

pub fn step_signed_number(current: &str, step: f64, dir: i8, fallback: f64) -> String {
    let step = if step > 0.0 { step } else { 0.05 };
    let value = match current.trim().parse::<f64>() {
        Ok(value) if value.is_finite() => {
            let snapped = (value / step).round() * step;
            snapped + f64::from(dir) * step
        }
        _ if fallback.is_finite() => (fallback / step).round() * step,
        _ => f64::from(dir) * step,
    };
    let value = if value.abs() < 1e-12 { 0.0 } else { value };
    tick_price(value, step)
}

const GTT_MIN_TRIGGER: f64 = 0.05;

pub fn gtt_default_trigger_percent(segment: &str) -> f64 {
    if segment.ends_with("-OPT") {
        10.0
    } else if segment.ends_with("-FUT") {
        2.0
    } else {
        5.0
    }
}

pub fn gtt_seed_trigger(ltp: f64, percent: f64, tick: f64) -> Option<String> {
    if ltp <= 0.0 {
        return None;
    }
    let tick = if tick > 0.0 { tick } else { 0.05 };
    let raw = ltp * (1.0 + percent / 100.0);
    let value = ((raw / tick) + 1e-9).floor() * tick;
    (value >= GTT_MIN_TRIGGER).then(|| tick_price(value, tick))
}

fn step_legs(current: &str, dir: i8) -> String {
    let base = current.trim().parse::<i64>().unwrap_or(2);
    (base + i64::from(dir)).clamp(2, 50).to_string()
}

fn on_tick(value: f64, tick: f64) -> bool {
    if tick <= 0.0 {
        return true;
    }
    let steps = (value / tick).round();
    (value - steps * tick).abs() < 1e-6
}

fn require_max_qty(state: &TicketState, quantity: u64) -> Result<(), TicketIssue> {
    require_max_qty_at(state, quantity, TicketField::Quantity)
}

fn require_max_qty_at(
    state: &TicketState,
    quantity: u64,
    field: TicketField,
) -> Result<(), TicketIssue> {
    if let Some(max) = state.max_order_quantity
        && quantity > u64::from(max)
    {
        return Err(FormIssue::at(
            field,
            format!("quantity {quantity} exceeds max order quantity {max}"),
        ));
    }
    Ok(())
}

fn require_on_tick(
    value: f64,
    name: &str,
    field: TicketField,
    tick: f64,
) -> Result<(), TicketIssue> {
    if on_tick(value, tick) {
        Ok(())
    } else {
        Err(FormIssue::at(
            field,
            format!("{name} must be a multiple of tick size {tick}"),
        ))
    }
}

fn parse_price(raw: &str, name: &str, field: TicketField) -> Result<f64, TicketIssue> {
    raw.parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && *value > 0.0)
        .ok_or_else(|| FormIssue::at(field, format!("{name} must be a positive number")))
}

fn parse_gtt_trigger(raw: &str, label: &str, field: TicketField) -> Result<f64, TicketIssue> {
    if raw.trim().is_empty() {
        return Err(FormIssue::at(field, format!("{label} is required")));
    }
    raw.trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && *value >= GTT_MIN_TRIGGER)
        .ok_or_else(|| {
            FormIssue::at(
                field,
                format!("Trigger cannot be created with {label} less than {GTT_MIN_TRIGGER}"),
            )
        })
}

fn parse_qty(state: &TicketState) -> Result<u64, TicketIssue> {
    parse_qty_at(state, &state.qty, TicketField::Quantity)
}

fn parse_qty_at(state: &TicketState, raw: &str, field: TicketField) -> Result<u64, TicketIssue> {
    let qty: u64 = raw
        .parse()
        .ok()
        .filter(|qty| i64::try_from(*qty).is_ok_and(|qty| qty > 0))
        .ok_or_else(|| FormIssue::at(field, "quantity must be a positive integer"))?;
    if state.lot_size > 1 && !qty.is_multiple_of(u64::from(state.lot_size)) {
        return Err(FormIssue::at(
            field,
            format!("quantity must be a multiple of lot size {}", state.lot_size),
        ));
    }
    Ok(qty)
}

pub fn build_position_conversion_confirm(
    state: &PositionConversionState,
) -> Result<ConfirmState, ConversionIssue> {
    let choice = state.choice().ok_or_else(|| {
        FormIssue::at(
            ConversionField::Bucket,
            "no convertible position quantity is available",
        )
    })?;
    let available = choice.signed_quantity.unsigned_abs();
    let quantity: u64 = state
        .qty
        .parse()
        .ok()
        .filter(|quantity| *quantity > 0)
        .ok_or_else(|| {
            FormIssue::at(
                ConversionField::Quantity,
                "quantity must be a positive integer",
            )
        })?;
    if quantity > available {
        return Err(FormIssue::at(
            ConversionField::Quantity,
            format!("quantity must not exceed available quantity {available}"),
        ));
    }
    if state.lot_size > 1 && !quantity.is_multiple_of(u64::from(state.lot_size)) {
        return Err(FormIssue::at(
            ConversionField::Quantity,
            format!("quantity must be a multiple of lot size {}", state.lot_size),
        ));
    }
    let new_product = state.new_product();
    let transaction_type = if choice.signed_quantity > 0 {
        "BUY"
    } else {
        "SELL"
    };
    let form = vec![
        ("exchange".to_string(), state.exchange.clone()),
        ("tradingsymbol".to_string(), state.tradingsymbol.clone()),
        ("transaction_type".to_string(), transaction_type.to_string()),
        (
            "position_type".to_string(),
            choice.position_type.wire().to_string(),
        ),
        ("quantity".to_string(), quantity.to_string()),
        ("old_product".to_string(), state.old_product.clone()),
        ("new_product".to_string(), new_product.to_string()),
    ];
    Ok(ConfirmState::plain(
        format!("Convert {}:{}", state.exchange, state.tradingsymbol),
        vec![
            ("Type".to_string(), choice.position_type.label().to_string()),
            ("Side".to_string(), transaction_type.to_string()),
            (
                "Product".to_string(),
                format!("{} → {new_product}", state.old_product),
            ),
            ("Quantity".to_string(), quantity.to_string()),
        ],
        PendingAction::ConvertPosition { form },
    ))
}

fn build_auction_confirm(
    state: &TicketState,
    auction_number: &str,
) -> Result<ConfirmState, TicketIssue> {
    let quantity = parse_qty(state)?;
    require_max_qty(state, quantity)?;
    let price = parse_price(&state.price, "price", TicketField::Price)?;
    require_on_tick(price, "price", TicketField::Price, state.tick_size)?;
    if auction_number.trim().is_empty() {
        return Err(FormIssue::general("auction number is required"));
    }
    let params = OrderParams::new()
        .exchange(wire(&state.exchange)?)
        .tradingsymbol(&state.tradingsymbol)
        .transaction_type(TransactionType::Sell)
        .product(Product::Cnc)
        .order_type(OrderType::Limit)
        .quantity(quantity.cast_signed())
        .price(price)
        .validity(Validity::Day)
        .auction_number(auction_number);
    Ok(ConfirmState::plain(
        format!("Auction SELL {}", state.label()),
        order_review(state, Variety::Auction, &params),
        PendingAction::Place {
            variety: Variety::Auction,
            params: Box::new(params),
        },
    ))
}

fn resolve_product(state: &TicketState) -> Result<&'static str, TicketIssue> {
    if state.variety_is_co() {
        if state.exchange != "NSE" {
            return Err(FormIssue::at(
                TicketField::Variety,
                "cover orders are available only on NSE equity",
            ));
        }
        return Ok("MIS");
    }
    let product = PRODUCTS[state.product];
    let allowed = state.product_choices();
    if !allowed.is_empty() && !allowed.contains(&product) {
        return Err(FormIssue::at(
            TicketField::Product,
            format!("{product} is not a valid product for {}", state.exchange),
        ));
    }
    Ok(product)
}

fn build_gtt_confirm(
    state: &TicketState,
    modify: Option<i64>,
    ltp: Option<f64>,
) -> Result<ConfirmState, TicketIssue> {
    if state.gtt_oco {
        return build_gtt_oco_confirm(state, modify, ltp);
    }
    let qty = parse_qty(state)?;
    require_max_qty(state, qty)?;
    let price = parse_price(&state.price, "price", TicketField::Price)?;
    let trigger = parse_gtt_trigger(&state.trigger, "trigger price", TicketField::Trigger)?;
    require_on_tick(price, "price", TicketField::Price, state.tick_size)?;
    require_on_tick(trigger, "trigger", TicketField::Trigger, state.tick_size)?;
    let product = resolve_product(state)?;
    let trailing_points = gtt_trailing_points(state)?;
    let last_price = gtt_last_price(state, ltp)?;
    require_off_last_price(trigger, last_price, TicketField::Trigger)?;
    let leg = GttTriggerParams::new(trigger, price, qty.cast_signed());
    let kind = match trailing_points {
        Some(trailing_points) => GttTrigger::TrailingSingle {
            leg,
            trailing_points,
        },
        None => GttTrigger::Single(leg),
    };
    let params = gtt_params(state, product, last_price, kind)?;
    let mut lines = vec![
        ("Symbol".to_string(), state.label()),
        ("Side".to_string(), state.side.label().to_string()),
        ("Qty".to_string(), qty.to_string()),
        ("Price".to_string(), format!("{price}")),
        ("Trigger".to_string(), format!("{trigger}")),
    ];
    if let Some(points) = trailing_points {
        lines.push(("Trailing".to_string(), format!("{points} points")));
    }
    Ok(gtt_confirmation(
        modify,
        format!("GTT {} {}", state.side.label(), state.label()),
        lines,
        params,
    ))
}

/// Kite reads a single trigger's direction from `last_price`, so a stand-in
/// can turn a stop loss into a trigger that fires at once.
fn gtt_last_price(state: &TicketState, ltp: Option<f64>) -> Result<f64, TicketIssue> {
    ltp.filter(|price| price.is_finite() && *price > 0.0)
        .ok_or_else(|| {
            FormIssue::general(format!(
                "no live price for {} yet; try again in a moment",
                state.label()
            ))
        })
}

#[expect(
    clippy::float_cmp,
    reason = "a trigger equals the LTP only when both parse to the same price"
)]
fn require_off_last_price(
    trigger: f64,
    last_price: f64,
    field: TicketField,
) -> Result<(), TicketIssue> {
    if trigger == last_price {
        return Err(FormIssue::at(
            field,
            format!("trigger cannot equal the LTP ({last_price})"),
        ));
    }
    Ok(())
}

/// A lead and a phrase for what fires a single trigger, such as "Fires on a" "fall to 1450".
pub fn gtt_trigger_move(params: &GttParams) -> Option<(&'static str, String)> {
    let (leg, trail) = match &params.trigger {
        GttTrigger::Single(leg) => (leg, None),
        GttTrigger::TrailingSingle {
            leg,
            trailing_points,
        } => (leg, Some(trailing_points)),
        _ => return None,
    };
    let trigger = leg.trigger_value;
    let below = trigger < params.last_price;
    Some(match (below, trail) {
        (true, None) => ("Fires on a", format!("fall to {trigger}")),
        (false, None) => ("Fires on a", format!("rise to {trigger}")),
        (true, Some(points)) => (
            "Fires on a",
            format!("fall to {trigger}, trails up by {points}"),
        ),
        // Not a trailing stop loss. Kite does not say how such a trigger moves or fires.
        (false, Some(_)) => ("Note:", format!("trigger {trigger} is above the LTP")),
    })
}

fn gtt_params(
    state: &TicketState,
    product: &str,
    last_price: f64,
    trigger: GttTrigger,
) -> Result<GttParams, TicketIssue> {
    Ok(GttParams::new(
        &state.tradingsymbol,
        wire(&state.exchange)?,
        last_price,
        wire(state.side.label())?,
        trigger,
    )
    .product(wire(product)?))
}

/// A new price must not change which way the market has to move to trigger a leg.
pub fn refresh_gtt_price(
    state: &TicketState,
    params: &mut GttParams,
    ltp: Option<f64>,
) -> Result<(), TicketIssue> {
    let latest = gtt_last_price(state, ltp)?;
    let same_side = |leg: &GttTriggerParams| {
        let trigger = leg.trigger_value;
        (params.last_price < trigger && latest < trigger)
            || (params.last_price > trigger && latest > trigger)
    };
    let unchanged = match &params.trigger {
        GttTrigger::Single(leg) | GttTrigger::TrailingSingle { leg, .. } => same_side(leg),
        GttTrigger::TwoLeg { lower, upper } | GttTrigger::TrailingTwoLeg { lower, upper, .. } => {
            same_side(lower) && same_side(upper)
        }
        _ => return Err(FormIssue::general("unsupported GTT trigger")),
    };
    if !unchanged {
        return Err(FormIssue::general(format!(
            "price reached or crossed a trigger (LTP {latest}); review the GTT again"
        )));
    }
    params.last_price = latest;
    Ok(())
}

fn require_oco_direction(side: Side, stoploss: f64, target: f64) -> Result<bool, TicketIssue> {
    if (stoploss - target).abs() < f64::EPSILON {
        return Err(FormIssue::at(
            TicketField::TargetTrigger,
            "OCO triggers must be different values",
        ));
    }
    let (stoploss_below, relation) = match side {
        Side::Sell => (true, "below"),
        Side::Buy => (false, "above"),
    };
    if (stoploss < target) == stoploss_below {
        return Ok(stoploss_below);
    }
    Err(FormIssue::at(
        TicketField::Trigger,
        format!(
            "{} OCO stop loss trigger must be {relation} the target trigger",
            side.label()
        ),
    ))
}

fn build_gtt_oco_confirm(
    state: &TicketState,
    modify: Option<i64>,
    ltp: Option<f64>,
) -> Result<ConfirmState, TicketIssue> {
    let side: TransactionType = wire(state.side.label())?;
    if let Some(refusal) = orders::oco_refusal(wire(&state.exchange)?, side) {
        return Err(FormIssue::at(TicketField::GttType, refusal));
    }
    let qty_a = parse_qty(state)?;
    require_max_qty(state, qty_a)?;
    let qty_b = parse_qty_at(state, &state.qty2, TicketField::TargetQuantity)?;
    require_max_qty_at(state, qty_b, TicketField::TargetQuantity)?;
    let price_a = parse_price(&state.price, "price", TicketField::Price)?;
    let trigger_a = parse_gtt_trigger(&state.trigger, "trigger price", TicketField::Trigger)?;
    let price_b = parse_price(&state.price2, "second price", TicketField::TargetPrice)?;
    let trigger_b = parse_gtt_trigger(
        &state.trigger2,
        "second trigger price",
        TicketField::TargetTrigger,
    )?;
    for (value, name, field) in [
        (price_a, "price", TicketField::Price),
        (trigger_a, "trigger", TicketField::Trigger),
        (price_b, "second price", TicketField::TargetPrice),
        (trigger_b, "second trigger", TicketField::TargetTrigger),
    ] {
        require_on_tick(value, name, field, state.tick_size)?;
    }
    let stoploss_below = require_oco_direction(state.side, trigger_a, trigger_b)?;
    let product = resolve_product(state)?;
    let trailing_points = gtt_trailing_points(state)?;
    let stoploss = GttTriggerParams::new(trigger_a, price_a, qty_a.cast_signed());
    let target = GttTriggerParams::new(trigger_b, price_b, qty_b.cast_signed());
    let (lower, upper) = if stoploss_below {
        (stoploss, target)
    } else {
        (target, stoploss)
    };
    let last_price = gtt_last_price(state, ltp)?;
    require_off_last_price(trigger_a, last_price, TicketField::Trigger)?;
    require_off_last_price(trigger_b, last_price, TicketField::TargetTrigger)?;
    for (leg, trigger, below, field) in [
        ("stop loss", trigger_a, stoploss_below, TicketField::Trigger),
        (
            "target",
            trigger_b,
            !stoploss_below,
            TicketField::TargetTrigger,
        ),
    ] {
        if (trigger < last_price) != below {
            let relation = if below { "below" } else { "above" };
            return Err(FormIssue::at(
                field,
                format!(
                    "{} OCO {leg} trigger must be {relation} the LTP ({last_price})",
                    state.side.label()
                ),
            ));
        }
    }
    let kind = match trailing_points {
        Some(trailing_points) => GttTrigger::TrailingTwoLeg {
            lower,
            upper,
            trailing_points,
        },
        None => GttTrigger::TwoLeg { lower, upper },
    };
    let params = gtt_params(state, product, last_price, kind)?;
    let describe = |leg: GttTriggerParams| {
        format!(
            "trg {} @ {} qty {}",
            leg.trigger_value, leg.limit_price, leg.quantity
        )
    };
    let mut lines = vec![
        ("Symbol".to_string(), state.label()),
        ("Side".to_string(), state.side.label().to_string()),
        ("Type".to_string(), "OCO (two-leg)".to_string()),
        ("Stop loss".to_string(), describe(stoploss)),
        ("Target".to_string(), describe(target)),
    ];
    if let Some(points) = trailing_points {
        lines.push(("Trailing".to_string(), format!("{points} points")));
    }
    Ok(gtt_confirmation(
        modify,
        format!("GTT OCO {} {}", state.side.label(), state.label()),
        lines,
        params,
    ))
}

fn gtt_trailing_points(state: &TicketState) -> Result<Option<f64>, TicketIssue> {
    if state.gtt_trailing {
        if state.side != Side::Sell {
            return Err(FormIssue::at(
                TicketField::Trailing,
                "trailing GTT is available only for SELL triggers",
            ));
        }
        parse_price(
            &state.trailing_points,
            "trailing points",
            TicketField::TrailPoints,
        )
        .map(Some)
    } else {
        Ok(None)
    }
}

fn gtt_confirmation(
    modify: Option<i64>,
    title: String,
    mut lines: Vec<(String, String)>,
    params: GttParams,
) -> ConfirmState {
    lines.push(("LTP".to_string(), params.last_price.to_string()));
    if let Some((lead, phrase)) = gtt_trigger_move(&params) {
        lines.push((lead.to_string(), phrase));
    }
    let params = Box::new(params);
    match modify {
        Some(trigger_id) => {
            lines.insert(0, ("Trigger ID".to_string(), trigger_id.to_string()));
            ConfirmState::plain(
                format!("MODIFY GTT {trigger_id}"),
                lines,
                PendingAction::ModifyGtt { trigger_id, params },
            )
        }
        None => ConfirmState::plain(title, lines, PendingAction::PlaceGtt { params }),
    }
}

fn iceberg_quantities(state: &TicketState, qty: u64) -> Result<Option<(u64, u64)>, TicketIssue> {
    if state.variety_is_iceberg() {
        let legs: u64 = state
            .iceberg_legs
            .trim()
            .parse()
            .ok()
            .filter(|legs| (2..=50).contains(legs))
            .ok_or_else(|| {
                FormIssue::at(TicketField::Legs, "iceberg legs must be between 2 and 50")
            })?;
        let per_leg = orders::iceberg_leg_quantity(
            &state.exchange,
            qty.cast_signed(),
            legs.cast_signed(),
            state.lot_size,
        )
        .map_err(|issue| ticket_issue(&issue))?
        .cast_unsigned();
        if let Some(fz) = state.freeze_quantity
            && per_leg > u64::from(fz)
        {
            return Err(FormIssue::at(
                TicketField::Legs,
                format!("iceberg per-leg quantity {per_leg} exceeds freeze limit {fz}"),
            ));
        }
        if let Some(max) = state.max_order_quantity
            && per_leg > u64::from(max)
        {
            return Err(FormIssue::at(
                TicketField::Legs,
                format!("iceberg per-leg quantity {per_leg} exceeds max order quantity {max}"),
            ));
        }
        Ok(Some((legs, per_leg)))
    } else {
        Ok(None)
    }
}

fn ticket_issue(issue: &OrderIssue) -> TicketIssue {
    let (field, name) = match issue.field {
        OrderField::OrderType => (TicketField::OrderType, "order type"),
        OrderField::Price => (TicketField::Price, "price"),
        OrderField::Trigger => (TicketField::Trigger, "trigger price"),
        OrderField::Protection => (TicketField::OrderType, "no market protection"),
        OrderField::Legs => (TicketField::Legs, "iceberg legs"),
        OrderField::Disclosed => (TicketField::Quantity, "disclosed quantity"),
        OrderField::Validity => (TicketField::Validity, "validity"),
        OrderField::Quantity => (TicketField::Quantity, "quantity"),
        OrderField::Variety => (TicketField::Variety, "variety"),
    };
    FormIssue::at(field, issue.message(name))
}

fn wire<T: serde::de::DeserializeOwned>(value: &str) -> Result<T, TicketIssue> {
    wire_value(value)
        .map_err(|_| FormIssue::general(format!("{value} orders are not supported here")))
}

fn typed_price(raw: &str) -> Option<f64> {
    raw.trim()
        .parse()
        .ok()
        .filter(|value: &f64| value.is_finite())
}

const AUTOMATIC_PROTECTION: f64 = -1.0;

/// The fields a modify may change, which a new order needs too.
fn changeable_params(state: &TicketState, qty: u64) -> OrderParams {
    let mut params = OrderParams::new().order_type(state.order_type);
    if state.quantity_editable() {
        params.quantity = Some(qty.cast_signed());
    }
    if orders::needs_price(state.order_type) {
        params.price = typed_price(&state.price);
    }
    let fresh_cover = state.variety_is_co() && state.modify.is_none();
    if fresh_cover || orders::is_stop(state.order_type) {
        params.trigger_price = typed_price(&state.trigger);
    }
    if state.market_protection_enabled()
        && (state.market_protection || !state.offers_closing_auction())
    {
        params.market_protection = Some(AUTOMATIC_PROTECTION);
    }
    params
}

fn require_order_on_tick(state: &TicketState, params: &OrderParams) -> Result<(), TicketIssue> {
    for (value, name, field) in [
        (params.price, "price", TicketField::Price),
        (params.trigger_price, "trigger price", TicketField::Trigger),
    ] {
        if let Some(value) = value {
            require_on_tick(value, name, field, state.tick_size)?;
        }
    }
    Ok(())
}

/// Reads the review off the parameters the request sends, so it cannot state
/// anything else. A modify marks what it leaves alone as unchanged.
fn order_review(
    state: &TicketState,
    variety: Variety,
    params: &OrderParams,
) -> Vec<(String, String)> {
    let modify = state.modify.as_ref();
    let mut lines: Vec<(String, String)> = Vec::new();
    let mut push = |row: &str, value: String| lines.push((row.to_string(), value));
    let kept = |value: &str| format!("{value} (unchanged)");

    if let Some(target) = modify {
        push("Order", target.order_id.clone());
    }
    if let Some(auction) = &params.auction_number {
        push("Auction", auction.clone());
    }
    push("Symbol", state.label());
    push(
        "Side",
        params
            .transaction_type
            .map_or_else(|| state.side.label().to_string(), |side| side.to_string()),
    );
    push(
        "Qty",
        modify_quantity(
            params.quantity,
            &state.qty,
            modify.map_or(0, |target| target.seen.filled),
        ),
    );
    if let Some(order_type) = params.order_type {
        push(
            "Type",
            match (params.price, params.trigger_price) {
                (Some(price), Some(trigger)) => format!("{order_type} @ {price} trg {trigger}"),
                (Some(price), None) => format!("{order_type} @ {price}"),
                (None, Some(trigger)) => format!("{order_type} trg {trigger}"),
                (None, None) => order_type.to_string(),
            },
        );
    }
    if let Some(product) = params.product {
        push("Product", product.to_string());
    } else if let Some(target) = modify {
        push("Product", kept(&target.product));
    }
    if let Some(validity) = params.validity {
        push(
            "Validity",
            validity_label(&validity.to_string(), params.validity_ttl),
        );
    } else if let Some(target) = modify {
        push("Validity", kept(&target.validity));
    }
    if let (Some(legs), Some(per_leg)) = (params.iceberg_legs, params.iceberg_quantity) {
        push("Iceberg", format!("{legs} legs × {per_leg}"));
    }
    if params.autoslice == Some(true) {
        push("Autoslice", "on".to_string());
    }
    if params.order_type.is_some_and(orders::needs_protection) {
        push(
            "Protection",
            if params.market_protection.is_some() {
                "automatic".to_string()
            } else if modify.is_some_and(|target| Some(target.order_type) == params.order_type) {
                "unchanged".to_string()
            } else {
                "Off (closing auction only)".to_string()
            },
        );
    }
    if modify.is_none() && variety != Variety::Regular {
        push("Variety", variety.to_string().to_ascii_uppercase());
    }
    lines
}

/// The quantity an order gets, or keeps when the request sends none.
fn modify_quantity(sent: Option<i64>, kept: &str, filled: u64) -> String {
    match (sent, filled) {
        (Some(quantity), 0) => quantity.to_string(),
        (Some(quantity), _) => {
            let left = quantity.cast_unsigned().saturating_sub(filled);
            format!("{quantity} ({filled} filled, {left} left)")
        }
        (None, 0) => format!("{kept} (unchanged)"),
        (None, _) => format!("{kept} (unchanged, {filled} filled)"),
    }
}

/// Brings an open modify review up to date with what has filled since.
pub fn refresh_modify_quantity(review: &mut ConfirmState, kept: &str, filled: u64) {
    if let PendingAction::Modify { params, .. } = &review.action
        && let Some((_, value)) = review.lines.iter_mut().find(|(row, _)| row == "Qty")
    {
        let now = modify_quantity(params.quantity, kept, filled);
        if *value != now {
            *value = now;
            // A press that waits to confirm was for the quantity shown before.
            review.viewport.take_confirm(None);
        }
    }
}

/// A modify sends the whole new quantity, with what has filled already. At that
/// quantity or below, nothing is left to fill, which is a cancel.
pub fn require_above_fill(state: &TicketState) -> Result<(), TicketIssue> {
    let Some(target) = &state.modify else {
        return Ok(());
    };
    let filled = target.seen.filled;
    if filled == 0 || !target.quantity_editable || parse_qty(state)? > filled {
        return Ok(());
    }
    Err(FormIssue::at(
        TicketField::Quantity,
        format!(
            "{filled} already filled, so the quantity must be higher. To drop the rest, cancel the order"
        ),
    ))
}

fn build_modify_confirm(
    state: &TicketState,
    target: &ModifyTarget,
) -> Result<ConfirmState, TicketIssue> {
    let qty = parse_qty(state)?;
    require_above_fill(state)?;
    let variety = wire(&target.variety)?;
    let params = changeable_params(state, qty);
    let existing = Existing {
        exchange: wire(&state.exchange)?,
        order_type: target.order_type,
        transaction_type: match state.side {
            Side::Buy => TransactionType::Buy,
            Side::Sell => TransactionType::Sell,
        },
    };
    orders::check_modify(variety, &params, Some(existing)).map_err(|issue| ticket_issue(&issue))?;
    require_order_on_tick(state, &params)?;
    if state.quantity_editable() {
        require_max_qty(state, qty)?;
    }
    Ok(ConfirmState::plain(
        format!("Modify {} {}", state.side.label(), state.label()),
        order_review(state, variety, &params),
        PendingAction::Modify {
            variety,
            order_id: target.order_id.clone(),
            parent_order_id: target.parent_order_id.clone(),
            params: Box::new(params),
        },
    ))
}

/// The hint in Kite's refusal of a regular order that it would take as an AMO. The
/// AMO that follows carries it as its tag.
pub const SWITCH_TO_AMO: &str = "switch_to_amo";

/// What the review of a ticket is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TicketReview {
    AsSet,
    /// The new order as an AMO. Kite did not take it as a regular one.
    Amo,
}

#[cfg(test)]
pub fn build_confirm(
    state: &TicketState,
    ltp: Option<f64>,
    seq: u64,
) -> Result<ConfirmState, TicketIssue> {
    build_confirm_as(state, ltp, seq, TicketReview::AsSet)
}

pub fn build_confirm_as(
    state: &TicketState,
    ltp: Option<f64>,
    seq: u64,
    review: TicketReview,
) -> Result<ConfirmState, TicketIssue> {
    if let TicketKind::Gtt { modify } = &state.kind {
        return build_gtt_confirm(state, modify.as_ref().map(|target| target.id), ltp);
    }
    if let TicketKind::Auction { auction_number } = &state.kind {
        return build_auction_confirm(state, auction_number);
    }
    if let Some(target) = &state.modify {
        return build_modify_confirm(state, target);
    }
    let qty = parse_qty(state)?;
    let variety = match review {
        TicketReview::AsSet => wire(state.active_variety())?,
        TicketReview::Amo => Variety::Amo,
    };
    let exchange: Exchange = wire(&state.exchange)?;
    let (validity, validity_ttl) = if state.variety_is_co() {
        ("DAY", None)
    } else {
        validity_params(state.validity, state.validity_ttl)
    };
    let mut params = changeable_params(state, qty)
        .exchange(exchange)
        .tradingsymbol(&state.tradingsymbol)
        .transaction_type(match state.side {
            Side::Buy => TransactionType::Buy,
            Side::Sell => TransactionType::Sell,
        })
        .validity(wire(validity)?);
    params.validity_ttl = validity_ttl.map(i64::from);
    params.autoslice = state.effective_autoslice().then_some(true);
    params.tag = (review == TicketReview::Amo).then(|| SWITCH_TO_AMO.to_string());
    orders::check_place(variety, &params).map_err(|issue| ticket_issue(&issue))?;
    require_order_on_tick(state, &params)?;
    params.product = Some(wire(resolve_product(state)?)?);
    if let Some((legs, per_leg)) = iceberg_quantities(state, qty)? {
        params.iceberg_legs = Some(legs.cast_signed());
        params.iceberg_quantity = Some(per_leg.cast_signed());
    } else if !state.effective_autoslice() {
        require_max_qty(state, qty)?;
    }

    let preview_request = serde_json::json!({
        "exchange": params.exchange,
        "tradingsymbol": params.tradingsymbol,
        "transaction_type": params.transaction_type,
        "variety": variety,
        "product": params.product,
        "order_type": params.order_type,
        "quantity": params.quantity,
        "price": params.price.unwrap_or(0.0),
        "trigger_price": params.trigger_price.unwrap_or(0.0),
        "market_protection": if params.market_protection.is_some() { -1 } else { 0 },
    });
    Ok(ConfirmState {
        title: format!("{} {}", state.side.label(), state.label()),
        lines: order_review(state, variety, &params),
        preview_request: Some(preview_request),
        preview_seq: Some(seq),
        margin: None,
        ticket_prefs: Some((segment_class(&state.exchange), state.prefs())),
        fno_quantity: state.fno_quantity_key.clone().zip(params.quantity),
        action: PendingAction::Place {
            variety,
            params: Box::new(params),
        },
        viewport: FormViewport::default(),
    })
}

/// What the action sends to Kite, sorted by field name.
#[cfg(test)]
pub(in crate::tui) fn wire_form(action: &PendingAction) -> Vec<(String, String)> {
    let client = kiteconnect::KiteConnect::builder("test").build().unwrap();
    let request = match action {
        PendingAction::Place { variety, params } => client
            .place_order(*variety, OrderParams::clone(params))
            .request()
            .clone(),
        PendingAction::Modify {
            variety,
            order_id,
            parent_order_id,
            params,
        } => crate::orders::modify_request(
            &client,
            *variety,
            order_id,
            parent_order_id.clone(),
            OrderParams::clone(params),
        ),
        PendingAction::PlaceGtt { params } => {
            client.place_gtt(GttParams::clone(params)).request().clone()
        }
        PendingAction::ModifyGtt { trigger_id, params } => client
            .modify_gtt(*trigger_id, GttParams::clone(params))
            .request()
            .clone(),
        other => panic!("expected a place or modify, got {other:?}"),
    };
    let kiteconnect::Body::Form(mut form) = request.body().clone() else {
        panic!("expected a form body");
    };
    form.sort();
    form
}

#[cfg(test)]
pub(in crate::tui) fn gtt_wire_form(
    action: &PendingAction,
) -> (String, serde_json::Value, serde_json::Value) {
    let form: std::collections::HashMap<_, _> = wire_form(action).into_iter().collect();
    (
        form["type"].clone(),
        serde_json::from_str(&form["condition"]).unwrap(),
        serde_json::from_str(&form["orders"]).unwrap(),
    )
}

#[cfg(test)]
#[path = "ticket/tests.rs"]
mod tests;
