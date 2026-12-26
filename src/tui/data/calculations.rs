use super::{
    Alert, AlertParams, AlertRhsType, AlertStatus, AlertTrigger, AlertType, Candle, Holding,
    MfHolding, Order, Position, Profile, TriggerQuote, Value,
};
use crate::tui::alerts::Attribute;

#[expect(
    clippy::cast_precision_loss,
    reason = "display P&L retains existing f64 quantity rounding"
)]
fn position_move_since_poll(row: &Position, live_ltp: Option<f64>) -> f64 {
    live_ltp.map_or(0.0, |ltp| {
        (ltp - row.last_price) * row.quantity as f64 * position_effective_multiplier(row)
    })
}

/// Kite Web shows `N/A` for an open position without an average price, and
/// leaves it out of the totals.
pub fn position_has_pnl(row: &Position) -> bool {
    row.quantity == 0 || row.average_price != 0.0
}

pub fn position_live_pnl(row: &Position, live_ltp: Option<f64>) -> f64 {
    if !position_has_pnl(row) {
        return 0.0;
    }
    row.pnl + position_move_since_poll(row, live_ltp)
}

/// Kite's `m2m` measures an overnight quantity from the previous close.
pub fn position_live_day_pnl(row: &Position, live_ltp: Option<f64>) -> f64 {
    if !position_has_pnl(row) {
        return 0.0;
    }
    row.m2m + position_move_since_poll(row, live_ltp)
}

/// Kite's position `Chg.`: the LTP move from the average price, unsigned by
/// side, so a short shows a fall as negative just as Kite Web does.
pub fn position_change_pct(row: &Position, ltp: f64) -> Option<f64> {
    (row.quantity != 0 && row.average_price > 0.0)
        .then(|| (ltp - row.average_price) / row.average_price * 100.0)
}

pub fn position_effective_multiplier(row: &Position) -> f64 {
    if row.multiplier == 0.0 {
        1.0
    } else {
        row.multiplier
    }
}

pub fn holding_total_quantity(row: &Holding) -> i64 {
    row.quantity
        + row.t1_quantity
        + row.collateral_quantity
        + row.mtf.as_ref().map_or(0, |mtf| mtf.quantity)
}

pub(crate) fn checked_holding_quantity(row: &Holding) -> Option<i64> {
    row.quantity
        .checked_add(row.t1_quantity)?
        .checked_add(row.collateral_quantity)?
        .checked_add(row.mtf.as_ref().map_or(0, |mtf| mtf.quantity))
}

pub fn holding_free_quantity(row: &Holding) -> i64 {
    row.quantity + row.t1_quantity
}

/// The MTF part of a holding as a row of its own, with the MTF quantity and
/// average price, as Kite Web's MTF filter shows it.
pub fn holding_mtf_part(row: &Holding) -> Option<Holding> {
    let mtf = row
        .mtf
        .as_ref()
        .filter(|mtf| mtf.quantity > 0 || mtf.used_quantity > 0)?;
    let mut part = row.clone();
    part.quantity = mtf.quantity;
    part.used_quantity = mtf.used_quantity;
    part.t1_quantity = 0;
    part.collateral_quantity = 0;
    part.average_price = mtf.average_price;
    part.mtf = None;
    Some(part)
}

pub fn holding_mark(row: &Holding, live_ltp: Option<f64>) -> f64 {
    live_ltp.unwrap_or(row.last_price)
}

pub fn holding_has_pnl(row: &Holding, live_ltp: Option<f64>) -> bool {
    !row.discrepancy && holding_mark(row, live_ltp) > 0.0
}

#[expect(
    clippy::cast_precision_loss,
    reason = "display P&L retains existing f64 quantity rounding"
)]
pub fn holding_live_pnl(row: &Holding, live_ltp: Option<f64>) -> f64 {
    (holding_mark(row, live_ltp) - row.average_price) * holding_total_quantity(row) as f64
}

#[expect(
    clippy::cast_precision_loss,
    reason = "display P&L retains existing f64 quantity rounding"
)]
pub fn holding_live_day_pnl(row: &Holding, live_ltp: Option<f64>) -> f64 {
    let change = holding_day_change(row, live_ltp).or(row.day_change);
    change.unwrap_or(0.0) * holding_total_quantity(row) as f64
}

/// The move since the previous close, or `None` when that is unknown. Without
/// a close price, Kite's day change still says what it was at the last refresh.
fn holding_day_change(row: &Holding, live_ltp: Option<f64>) -> Option<f64> {
    let mark = holding_mark(row, live_ltp);
    if mark == 0.0 {
        return None;
    }
    if row.close_price > 0.0 {
        return Some(mark - row.close_price);
    }
    row.day_change
        .filter(|change| *change != 0.0 && row.last_price > 0.0)
        .map(|change| change + (mark - row.last_price))
}

pub fn holding_day_pct(row: &Holding, live_ltp: Option<f64>) -> Option<f64> {
    let change = holding_day_change(row, live_ltp)?;
    let close = if row.close_price > 0.0 {
        row.close_price
    } else {
        holding_mark(row, live_ltp) - change
    };
    (close > 0.0).then(|| change / close * 100.0)
}

pub fn mf_invested(row: &MfHolding) -> f64 {
    row.quantity * row.average_price
}

pub fn mf_current(row: &MfHolding) -> f64 {
    row.quantity * row.last_price
}

/// Kite sends a `pnl` of 0 for every fund, so this works it out.
pub fn mf_pnl(row: &MfHolding) -> f64 {
    row.quantity * (row.last_price - row.average_price)
}

pub fn mf_return_pct(row: &MfHolding) -> Option<f64> {
    (row.average_price != 0.0)
        .then(|| (row.last_price - row.average_price) / row.average_price * 100.0)
}

/// Kite often sends no previous NAV. A day change still says what it was.
pub fn mf_previous_nav(row: &MfHolding) -> Option<f64> {
    let known = |price: &f64| *price != 0.0;
    row.close_price.filter(known).or_else(|| {
        row.day_change
            .filter(known)
            .map(|change| row.last_price - change)
    })
}

pub fn mf_day_change_pct(row: &MfHolding) -> Option<f64> {
    row.close_price
        .is_some_and(|price| price != 0.0)
        .then(|| row.day_change_percentage.unwrap_or(0.0))
}

pub fn order_is_open(row: &Order) -> bool {
    crate::orders::is_open_status(&row.status)
}

pub fn order_validity_label(row: &Order) -> String {
    match (row.validity.as_str(), row.validity_ttl) {
        ("TTL", Some(minutes)) if minutes > 0 => format!("TTL {minutes}m"),
        _ => row.validity.clone(),
    }
}

pub fn order_kind_label(row: &Order) -> &'static str {
    if row.variety == "iceberg" {
        "ICEBERG"
    } else if row
        .tags
        .iter()
        .any(|tag| tag == "autoslice" || tag.starts_with("autoslice:"))
    {
        "AUTOSLICE"
    } else {
        match row.variety.as_str() {
            "amo" => "AMO",
            "co" => "CO",
            _ => "",
        }
    }
}

pub fn alert_label(row: &Alert) -> String {
    crate::tui::format::instrument_label(&row.lhs_exchange, &row.lhs_tradingsymbol)
}

pub fn alert_is_enabled(row: &Alert) -> bool {
    row.status == AlertStatus::Enabled
}

pub fn alert_is_ato(row: &Alert) -> bool {
    row.alert_type == AlertType::Ato
}

pub fn alert_wire_type(row: &Alert) -> AlertType {
    if alert_is_ato(row) {
        AlertType::Ato
    } else {
        AlertType::Simple
    }
}

pub fn alert_basket_len(row: &Alert) -> Option<usize> {
    row.basket.as_ref().map(|basket| basket.items.len())
}

pub fn alert_condition(row: &Alert) -> String {
    let rhs = if row.rhs_type == "instrument" {
        format!(
            "{}(\"{}:{}\")",
            row.rhs_attribute.as_deref().unwrap_or(""),
            row.rhs_exchange.as_deref().unwrap_or(""),
            row.rhs_tradingsymbol.as_deref().unwrap_or("")
        )
    } else {
        row.rhs_constant.to_string()
    };
    format!(
        "{} {} {}",
        Attribute::label_for_wire(&row.lhs_attribute),
        row.operator,
        rhs
    )
}

#[expect(
    clippy::float_cmp,
    reason = "duplicate alerts require exactly equal user levels"
)]
pub fn alert_matches_params(row: &Alert, params: &AlertParams) -> bool {
    row.alert_type == AlertType::Simple
        && row.status == AlertStatus::Enabled
        && row.rhs_type == AlertRhsType::Constant.to_string()
        && row.lhs_exchange.eq_ignore_ascii_case(&params.lhs_exchange)
        && row
            .lhs_tradingsymbol
            .eq_ignore_ascii_case(&params.lhs_tradingsymbol)
        && row.lhs_attribute == params.lhs_attribute
        && row.operator == params.operator.to_string()
        && row.rhs_constant == params.rhs_constant
}

pub fn trigger_placed_orders(row: &AlertTrigger) -> bool {
    !matches!(row.order_meta, None | Some(Value::Null))
}

pub fn trigger_quote(row: &AlertTrigger) -> Option<&TriggerQuote> {
    row.meta.first()
}

pub fn profile_requires_holdings_authorisation(row: &Profile) -> bool {
    row.meta.poa.as_deref() == Some("consent")
}

pub fn candle_timestamp(candle: &Candle) -> String {
    candle.date.format("%Y-%m-%d %H:%M:%S").to_string()
}
