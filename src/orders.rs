//! What Kite accepts in an order. The CLI and the TUI both build `OrderParams`
//! and check them here, so each rule is written once.

use kiteconnect::{Exchange, OrderParams, OrderType, TransactionType, Variety};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderField {
    OrderType,
    Price,
    Trigger,
    Protection,
    Legs,
}

/// A rule an order breaks. Each interface names the field in its own words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderIssue {
    pub field: OrderField,
    rule: String,
}

impl OrderIssue {
    fn new(field: OrderField, rule: impl Into<String>) -> Self {
        Self {
            field,
            rule: rule.into(),
        }
    }

    #[must_use]
    pub fn message(&self, field_name: &str) -> String {
        self.rule.replace("{field}", field_name)
    }
}

/// The order a modify changes, when it is known.
#[derive(Debug, Clone, Copy)]
pub struct Existing {
    pub exchange: Exchange,
    pub order_type: OrderType,
}

#[must_use]
pub fn needs_price(order_type: OrderType) -> bool {
    matches!(order_type, OrderType::Limit | OrderType::Sl)
}

#[must_use]
pub fn is_stop(order_type: OrderType) -> bool {
    matches!(order_type, OrderType::Sl | OrderType::SlM)
}

#[must_use]
pub fn needs_protection(order_type: OrderType) -> bool {
    matches!(order_type, OrderType::Market | OrderType::SlM)
}

/// Whether an order can still execute. An order being modified or cancelled is
/// live until the exchange confirms, so every request state counts.
#[must_use]
pub fn is_open_status(status: &str) -> bool {
    let status = status.to_ascii_uppercase();
    status == "OPEN" || status.ends_with("PENDING") || status.ends_with("RECEIVED")
}

/// Only a regular cash MARKET order may omit market protection, in the closing
/// auction. Kite checks the instrument and the window.
#[must_use]
pub fn may_omit_protection(exchange: Exchange, variety: Variety, order_type: OrderType) -> bool {
    matches!(exchange, Exchange::Nse | Exchange::Bse)
        && variety == Variety::Regular
        && order_type == OrderType::Market
}

fn positive(value: Option<f64>) -> bool {
    value.is_some_and(|value| value > 0.0)
}

fn omitted_protection() -> OrderIssue {
    OrderIssue::new(
        OrderField::Protection,
        "{field} is only for regular NSE or BSE MARKET orders in the closing auction",
    )
}

/// # Errors
/// Returns the first rule a new order breaks.
pub fn check_place(variety: Variety, params: &OrderParams) -> Result<(), OrderIssue> {
    let Some(order_type) = params.order_type else {
        return Ok(());
    };
    let cover = variety == Variety::Co;
    if cover && !matches!(order_type, OrderType::Market | OrderType::Limit) {
        return Err(OrderIssue::new(
            OrderField::OrderType,
            "cover orders support MARKET or LIMIT entry orders",
        ));
    }
    if needs_price(order_type) && !positive(params.price) {
        return Err(OrderIssue::new(
            OrderField::Price,
            "{field} must be greater than 0 for LIMIT and SL orders",
        ));
    }
    if (cover || is_stop(order_type)) && !positive(params.trigger_price) {
        return Err(OrderIssue::new(
            OrderField::Trigger,
            if cover {
                "{field} must be greater than 0 for cover orders"
            } else {
                "{field} must be greater than 0 for SL and SL-M orders"
            },
        ));
    }
    if cover
        && order_type == OrderType::Limit
        && let (Some(price), Some(trigger)) = (params.price, params.trigger_price)
    {
        let wrong_side = match params.transaction_type {
            Some(TransactionType::Buy) => (trigger > price).then_some("higher"),
            Some(TransactionType::Sell) => (trigger < price).then_some("lower"),
            _ => None,
        };
        if let Some(side) = wrong_side {
            return Err(OrderIssue::new(
                OrderField::Trigger,
                format!("cover-order trigger cannot be {side} than price"),
            ));
        }
    }
    if needs_protection(order_type)
        && params.market_protection.is_none()
        && !params
            .exchange
            .is_some_and(|exchange| may_omit_protection(exchange, variety, order_type))
    {
        return Err(omitted_protection());
    }
    Ok(())
}

/// Without `existing`, checks only what the changed fields say on their own.
///
/// # Errors
/// Returns the first rule a change to an open order breaks.
pub fn check_modify(
    variety: Variety,
    params: &OrderParams,
    existing: Option<Existing>,
) -> Result<(), OrderIssue> {
    let order_type = params.order_type;
    let broken = |value: Option<f64>, needed: fn(OrderType) -> bool| {
        let required = existing.is_some() && order_type.is_some_and(needed);
        let sent = value.is_some() && order_type.is_none_or(needed);
        (required || sent) && !positive(value)
    };
    if broken(params.price, needs_price) {
        return Err(OrderIssue::new(
            OrderField::Price,
            "{field} must be greater than 0",
        ));
    }
    if broken(params.trigger_price, is_stop) {
        return Err(OrderIssue::new(
            OrderField::Trigger,
            "{field} must be greater than 0",
        ));
    }
    if let Some(order_type) = order_type
        && needs_protection(order_type)
        && params.market_protection.is_none()
        // An order that keeps its type keeps its protection.
        && existing.is_none_or(|order| order.order_type != order_type)
    {
        let exchange = existing.map_or(Exchange::Nse, |order| order.exchange);
        if !may_omit_protection(exchange, variety, order_type) {
            return Err(omitted_protection());
        }
    }
    Ok(())
}

/// Kite web's quantity per iceberg leg: the order split evenly across the
/// legs, rounded up to a whole number of lots.
///
/// # Errors
/// Returns an error if the order has fewer lots than legs.
pub fn iceberg_leg_quantity(
    exchange: &str,
    quantity: i64,
    legs: i64,
    lot_size: u32,
) -> Result<i64, OrderIssue> {
    let lot = i64::from(lot_size.max(1));
    if quantity / lot < legs {
        let unit = if matches!(exchange, "NSE" | "BSE") {
            "qty."
        } else {
            "lots"
        };
        return Err(OrderIssue::new(
            OrderField::Legs,
            format!("Order {unit} should be greater than Iceberg legs"),
        ));
    }
    let per_leg = legs.max(1) * lot;
    let lots = quantity / per_leg + i64::from(quantity % per_leg != 0);
    Ok(lots * lot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iceberg_legs_split_like_kite_web_and_round_up_to_whole_lots() {
        for (quantity, legs, lot, per_leg) in [
            (100, 4, 1, 25),
            (101, 4, 1, 26),
            (i64::MAX, 2, 1, 4_611_686_018_427_387_904),
            (750, 4, 75, 225),
            (750, 10, 75, 75),
            (9000, 3, 0, 3000),
        ] {
            assert_eq!(
                iceberg_leg_quantity("NFO", quantity, legs, lot),
                Ok(per_leg),
                "{quantity} over {legs} legs of lot {lot}"
            );
        }
        for (exchange, quantity, lot, unit) in [("NFO", 75, 75, "lots"), ("NSE", 4, 1, "qty.")] {
            let issue = iceberg_leg_quantity(exchange, quantity, 5, lot).unwrap_err();
            assert_eq!(issue.field, OrderField::Legs);
            assert_eq!(
                issue.message(""),
                format!("Order {unit} should be greater than Iceberg legs")
            );
        }
    }

    #[test]
    fn a_cover_order_trigger_must_sit_on_the_loss_side_of_its_price() {
        for (side, trigger, wrong) in [
            (TransactionType::Buy, 99.0, None),
            (TransactionType::Buy, 100.0, None),
            (TransactionType::Buy, 101.0, Some("higher")),
            (TransactionType::Sell, 101.0, None),
            (TransactionType::Sell, 100.0, None),
            (TransactionType::Sell, 99.0, Some("lower")),
        ] {
            let params = OrderParams::new()
                .transaction_type(side)
                .order_type(OrderType::Limit)
                .price(100.0)
                .trigger_price(trigger);
            assert_eq!(
                check_place(Variety::Co, &params)
                    .err()
                    .map(|issue| issue.message("")),
                wrong.map(|word| format!("cover-order trigger cannot be {word} than price"))
            );
        }
    }

    #[test]
    fn a_modify_of_a_known_order_needs_what_its_new_type_needs() {
        let existing = Some(Existing {
            exchange: Exchange::Nfo,
            order_type: OrderType::Limit,
        });
        let check = |params: &OrderParams, existing| {
            check_modify(Variety::Regular, params, existing)
                .err()
                .map(|issue| issue.field)
        };
        let limit = OrderParams::new().order_type(OrderType::Limit);
        assert_eq!(check(&limit, existing), Some(OrderField::Price));
        assert_eq!(check(&limit, None), None, "the open order may have a price");
        let stop = OrderParams::new().order_type(OrderType::SlM);
        assert_eq!(check(&stop, existing), Some(OrderField::Trigger));
        let market = OrderParams::new().order_type(OrderType::Market);
        assert_eq!(check(&market, existing), Some(OrderField::Protection));
        assert_eq!(check(&market.market_protection(-1.0), existing), None);
    }
}
