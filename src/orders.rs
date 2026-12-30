//! What Kite accepts in an order. The CLI and the TUI both build `OrderParams`
//! and check them here, so each rule is written once.

use kiteconnect::{
    Body, Exchange, KiteConnect, OrderParams, OrderType, Request, TransactionType, Validity,
    Variety,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderField {
    OrderType,
    Price,
    Trigger,
    Protection,
    Legs,
    Disclosed,
    Validity,
    Quantity,
    Variety,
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
    pub transaction_type: TransactionType,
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

/// Why Kite does not take an OCO GTT on this side. A stock's OCO can only sell.
#[must_use]
pub fn oco_refusal(exchange: Exchange, side: TransactionType) -> Option<&'static str> {
    (matches!(exchange, Exchange::Nse | Exchange::Bse) && side == TransactionType::Buy)
        .then_some("a BUY OCO is available only for F&O contracts, not on NSE or BSE")
}

/// Whether an order on `exchange` can expire after some minutes.
#[must_use]
pub fn takes_ttl(exchange: Exchange) -> bool {
    !matches!(exchange, Exchange::Bfo | Exchange::Mcx)
}

/// Whether an order on `exchange` can be an iceberg.
#[must_use]
pub fn takes_iceberg(exchange: Exchange) -> bool {
    !matches!(exchange, Exchange::Mcx | Exchange::Bcd | Exchange::Nco)
}

const ICEBERG_MIN_EQUITY_VALUE: f64 = 100_000.0;
const ICEBERG_MIN_FNO_LOTS: i64 = 5;

/// What Kite asks of an iceberg order apart from its lots, in Kite web's words.
fn check_iceberg(params: &OrderParams, order_type: OrderType) -> Result<(), OrderIssue> {
    if let Some(exchange) = params.exchange
        && !takes_iceberg(exchange)
    {
        return Err(OrderIssue::new(
            OrderField::Variety,
            format!("iceberg orders are not available on {exchange}"),
        ));
    }
    if !needs_price(order_type) {
        return Err(OrderIssue::new(
            OrderField::OrderType,
            "iceberg orders support LIMIT or SL orders",
        ));
    }
    if let (Some(quantity), Some(legs)) = (params.quantity, params.iceberg_legs)
        && quantity < legs
    {
        return Err(OrderIssue::new(
            OrderField::Legs,
            "{field} cannot be more than the order quantity",
        ));
    }
    let (Some(Exchange::Nse | Exchange::Bse), Some(price), Some(quantity)) =
        (params.exchange, params.price, params.quantity)
    else {
        return Ok(());
    };
    #[expect(
        clippy::cast_precision_loss,
        reason = "minimum order value compares quantity with an f64 price"
    )]
    let value = quantity as f64 * price;
    if price > 0.0 && value < ICEBERG_MIN_EQUITY_VALUE {
        let min_qty = (ICEBERG_MIN_EQUITY_VALUE / price).ceil();
        return Err(OrderIssue::new(
            OrderField::Quantity,
            format!(
                "Equity Iceberg orders require minimum 1,00,000 value, set order qty. to \
                 atleast {min_qty:.0} (current value: {value:.2})"
            ),
        ));
    }
    Ok(())
}

fn positive(value: Option<f64>) -> bool {
    value.is_some_and(|value| value > 0.0)
}

/// The side, and how the trigger sits past the price, when it does. A BUY stop
/// fills at its price or lower once the trigger trades, so the trigger cannot
/// be higher than the price; a SELL stop is the mirror image. Kite refuses
/// either.
fn trigger_past_price(
    side: Option<TransactionType>,
    params: &OrderParams,
) -> Option<(&'static str, &'static str)> {
    let (price, trigger) = params.price.zip(params.trigger_price)?;
    match side? {
        TransactionType::Buy => (trigger > price).then_some(("BUY", "higher")),
        TransactionType::Sell => (trigger < price).then_some(("SELL", "lower")),
        _ => None,
    }
}

fn check_stop_limit(side: Option<TransactionType>, params: &OrderParams) -> Result<(), OrderIssue> {
    trigger_past_price(side, params).map_or(Ok(()), |(side, way)| {
        Err(OrderIssue::new(
            OrderField::Trigger,
            format!("{{field}} cannot be {way} than the price of a {side} SL order"),
        ))
    })
}

fn omitted_protection() -> OrderIssue {
    OrderIssue::new(
        OrderField::Protection,
        "{field} is only for regular NSE or BSE MARKET orders in the closing auction",
    )
}

/// Kite offers no disclosed quantity on equity derivatives, and the market can
/// be shown at most the whole order. A change that leaves the quantity out is
/// not checked against it, as the open order's quantity is unknown.
fn check_disclosed(exchange: Option<Exchange>, params: &OrderParams) -> Result<(), OrderIssue> {
    let Some(disclosed) = params.disclosed_quantity.filter(|quantity| *quantity > 0) else {
        return Ok(());
    };
    let rule = if matches!(exchange, Some(Exchange::Nfo | Exchange::Bfo)) {
        "{field} is not supported on NFO or BFO"
    } else if params.quantity.is_some_and(|quantity| disclosed > quantity) {
        "{field} cannot be more than the order quantity"
    } else {
        return Ok(());
    };
    Err(OrderIssue::new(OrderField::Disclosed, rule))
}

/// The least an exchange lets a new order disclose, as a percentage of the
/// order. An open order is not checked: what counts there is not documented.
fn check_least_disclosed(params: &OrderParams) -> Result<(), OrderIssue> {
    let (Some(quantity), Some(disclosed)) = (params.quantity, params.disclosed_quantity) else {
        return Ok(());
    };
    let (percent, segment) = match params.exchange {
        Some(Exchange::Nse | Exchange::Bse) => (10, "NSE and BSE"),
        Some(Exchange::Cds | Exchange::Bcd) => (10, "CDS and BCD"),
        Some(Exchange::Mcx) => (25, "MCX"),
        _ => return Ok(()),
    };
    if disclosed > 0 && i128::from(disclosed) * 100 < i128::from(quantity) * percent {
        return Err(OrderIssue::new(
            OrderField::Disclosed,
            format!("{{field}} must be at least {percent}% of the order quantity on {segment}"),
        ));
    }
    Ok(())
}

/// Kite takes these values and drops them: a LIMIT order with a trigger price
/// goes to the market at once. A cover order's trigger is for its exit, so it
/// belongs with any entry.
fn check_unused(
    variety: Variety,
    order_type: OrderType,
    params: &OrderParams,
) -> Result<(), OrderIssue> {
    let (field, rule) = if !needs_price(order_type) && positive(params.price) {
        (
            OrderField::Price,
            "{field} applies only to LIMIT and SL orders",
        )
    } else if variety != Variety::Co && !is_stop(order_type) && positive(params.trigger_price) {
        (
            OrderField::Trigger,
            "{field} applies only to SL, SL-M and cover orders",
        )
    } else if !needs_protection(order_type) && params.market_protection.is_some() {
        (
            OrderField::Protection,
            "market protection applies only to MARKET and SL-M orders",
        )
    } else {
        return Ok(());
    };
    Err(OrderIssue::new(field, rule))
}

/// # Errors
/// Returns the first rule a new order breaks.
pub fn check_place(variety: Variety, params: &OrderParams) -> Result<(), OrderIssue> {
    check_disclosed(params.exchange, params)?;
    check_least_disclosed(params)?;
    if params.validity == Some(Validity::Ttl)
        && let Some(exchange) = params.exchange
        && !takes_ttl(exchange)
    {
        return Err(OrderIssue::new(
            OrderField::Validity,
            format!("{{field}} TTL is not supported on {exchange}"),
        ));
    }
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
    if variety == Variety::Iceberg {
        check_iceberg(params, order_type)?;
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
        && let Some((_, way)) = trigger_past_price(params.transaction_type, params)
    {
        return Err(OrderIssue::new(
            OrderField::Trigger,
            format!("cover-order trigger cannot be {way} than price"),
        ));
    }
    if order_type == OrderType::Sl {
        check_stop_limit(params.transaction_type, params)?;
    }
    check_unused(variety, order_type, params)?;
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
    check_disclosed(existing.map(|order| order.exchange), params)?;
    let order_type = params.order_type;
    if let Some(order_type) = order_type.or_else(|| existing.map(|order| order.order_type)) {
        check_unused(variety, order_type, params)?;
    } else if positive(params.price) && params.market_protection.is_some() {
        return Err(OrderIssue::new(
            OrderField::Protection,
            "no order type takes both a price and market protection",
        ));
    }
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
    // A modify sends both prices of an SL order it changes, and the side of
    // the open order cannot change, so the pair can be checked when it is known.
    if let Some(order) = existing
        && order_type.unwrap_or(order.order_type) == OrderType::Sl
    {
        check_stop_limit(Some(order.transaction_type), params)?;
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
/// Returns an error if the order has fewer lots than legs, or than Kite asks
/// of an F&O iceberg.
pub fn iceberg_leg_quantity(
    exchange: &str,
    quantity: i64,
    legs: i64,
    lot_size: u32,
) -> Result<i64, OrderIssue> {
    let lot = i64::from(lot_size.max(1));
    let equity = matches!(exchange, "NSE" | "BSE");
    if !equity && quantity / lot < ICEBERG_MIN_FNO_LOTS {
        return Err(OrderIssue::new(
            OrderField::Quantity,
            if lot == 1 {
                "F&O Iceberg orders require minimum 5 lots/qty.".to_string()
            } else {
                format!(
                    "F&O Iceberg orders require minimum 5 lots (or {} order qty.)",
                    lot * ICEBERG_MIN_FNO_LOTS
                )
            },
        ));
    }
    if quantity / lot < legs {
        let unit = if equity { "qty." } else { "lots" };
        return Err(OrderIssue::new(
            OrderField::Legs,
            format!("Order {unit} should be greater than Iceberg legs"),
        ));
    }
    let per_leg = legs.max(1) * lot;
    let lots = quantity / per_leg + i64::from(quantity % per_leg != 0);
    Ok(lots * lot)
}

/// `OrderParams` has no field for the parent of a cover order's second leg.
pub fn modify_request(
    client: &KiteConnect,
    variety: Variety,
    order_id: &str,
    parent_order_id: Option<String>,
    params: OrderParams,
) -> Request {
    let request = client
        .modify_order(variety, order_id, params)
        .request()
        .clone();
    match (parent_order_id, request.body()) {
        (Some(parent), Body::Form(form)) => {
            let mut form = form.clone();
            form.push(("parent_order_id".to_string(), parent));
            request.form(form)
        }
        _ => request,
    }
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
        for (exchange, quantity, lot, unit) in [("NFO", 375, 75, "lots"), ("NSE", 5, 1, "qty.")] {
            let issue = iceberg_leg_quantity(exchange, quantity, 6, lot).unwrap_err();
            assert_eq!(issue.field, OrderField::Legs);
            assert_eq!(
                issue.message(""),
                format!("Order {unit} should be greater than Iceberg legs")
            );
        }
    }

    fn limit_order(exchange: Exchange, quantity: i64) -> OrderParams {
        OrderParams::new()
            .exchange(exchange)
            .order_type(OrderType::Limit)
            .price(1500.0)
            .quantity(quantity)
    }

    #[test]
    fn a_new_order_discloses_at_least_what_its_exchange_asks() {
        for (exchange, quantity, disclosed, percent) in [
            (Exchange::Nse, 100, 9, Some(10)),
            (Exchange::Nse, 100, 10, None),
            (Exchange::Nse, 100, 0, None),
            (Exchange::Nse, 15, 1, Some(10)),
            (Exchange::Nse, 15, 2, None),
            (Exchange::Bse, 100, 9, Some(10)),
            (Exchange::Cds, 100, 9, Some(10)),
            (Exchange::Bcd, 100, 9, Some(10)),
            (Exchange::Mcx, 100, 24, Some(25)),
            (Exchange::Mcx, 100, 25, None),
            (Exchange::Nse, i64::MAX, 1, Some(10)),
        ] {
            let params = limit_order(exchange, quantity).disclosed_quantity(disclosed);
            let issue = check_place(Variety::Regular, &params).err();
            assert_eq!(
                issue.map(|issue| issue
                    .message("it")
                    .split(" on ")
                    .next()
                    .unwrap()
                    .to_string()),
                percent
                    .map(|percent| format!("it must be at least {percent}% of the order quantity")),
                "{disclosed} of {quantity} on {exchange}"
            );
        }
    }

    #[test]
    fn ttl_validity_is_refused_where_kite_does_not_offer_it() {
        for (exchange, refused) in [
            (Exchange::Nse, false),
            (Exchange::Nfo, false),
            (Exchange::Bfo, true),
            (Exchange::Mcx, true),
        ] {
            let params = limit_order(exchange, 20).validity(Validity::Ttl);
            assert_eq!(
                check_place(Variety::Regular, &params)
                    .err()
                    .map(|issue| issue.field),
                refused.then_some(OrderField::Validity),
                "{exchange}"
            );
            let day = limit_order(exchange, 20).validity(Validity::Day);
            assert_eq!(check_place(Variety::Regular, &day), Ok(()), "{exchange}");
        }
    }

    #[test]
    fn an_iceberg_order_needs_a_limit_price() {
        for (order_type, refused) in [
            (OrderType::Limit, false),
            (OrderType::Sl, false),
            (OrderType::Market, true),
            (OrderType::SlM, true),
        ] {
            let mut params = limit_order(Exchange::Nse, 1000).order_type(order_type);
            params.trigger_price = is_stop(order_type).then_some(1500.0);
            assert_eq!(
                check_place(Variety::Iceberg, &params)
                    .err()
                    .map(|issue| issue.field),
                refused.then_some(OrderField::OrderType),
                "{order_type}"
            );
        }
    }

    #[test]
    fn a_change_to_an_open_derivative_order_cannot_disclose_a_quantity() {
        let params = OrderParams::new().disclosed_quantity(25);
        let check = |exchange| {
            let existing = Existing {
                exchange,
                order_type: OrderType::Limit,
                transaction_type: TransactionType::Buy,
            };
            check_modify(Variety::Regular, &params, Some(existing))
                .err()
                .map(|issue| issue.field)
        };
        assert_eq!(check(Exchange::Nfo), Some(OrderField::Disclosed));
        assert_eq!(check(Exchange::Nse), None);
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
            transaction_type: TransactionType::Buy,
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

    #[test]
    fn an_sl_trigger_cannot_pass_its_price() {
        for (side, trigger, wrong) in [
            (TransactionType::Buy, 99.0, None),
            (TransactionType::Buy, 100.0, None),
            (
                TransactionType::Buy,
                100.05,
                Some("higher than the price of a BUY"),
            ),
            (TransactionType::Sell, 101.0, None),
            (TransactionType::Sell, 100.0, None),
            (
                TransactionType::Sell,
                99.95,
                Some("lower than the price of a SELL"),
            ),
        ] {
            let params = OrderParams::new()
                .exchange(Exchange::Nse)
                .transaction_type(side)
                .order_type(OrderType::Sl)
                .price(100.0)
                .trigger_price(trigger);
            let issue = check_place(Variety::Regular, &params).err();
            assert_eq!(
                issue.as_ref().map(|issue| issue.field),
                wrong.map(|_| OrderField::Trigger),
                "{side:?} trigger {trigger}"
            );
            assert_eq!(
                issue.map(|issue| issue.message("trigger price")),
                wrong.map(|words| format!("trigger price cannot be {words} SL order")),
                "{side:?} trigger {trigger}"
            );
        }
    }

    #[test]
    fn a_value_the_order_type_does_not_use_is_refused() {
        let order = |order_type: OrderType| {
            let mut params = limit_order(Exchange::Nse, 10);
            params.order_type = Some(order_type);
            params.transaction_type = Some(TransactionType::Buy);
            params.price = needs_price(order_type).then_some(100.0);
            params.trigger_price = is_stop(order_type).then_some(90.0);
            params.market_protection = needs_protection(order_type).then_some(-1.0);
            params
        };
        let refusal = |variety, params: &OrderParams| {
            check_place(variety, params)
                .map_err(|issue| (issue.field, issue.message("--flag")))
                .err()
        };
        for order_type in [
            OrderType::Limit,
            OrderType::Market,
            OrderType::Sl,
            OrderType::SlM,
        ] {
            assert_eq!(refusal(Variety::Regular, &order(order_type)), None);

            let mut priced = order(order_type);
            priced.price = Some(100.0);
            assert_eq!(
                refusal(Variety::Regular, &priced),
                (!needs_price(order_type)).then(|| (
                    OrderField::Price,
                    "--flag applies only to LIMIT and SL orders".to_string()
                ))
            );

            let mut triggered = order(order_type);
            triggered.trigger_price = Some(90.0);
            assert_eq!(
                refusal(Variety::Regular, &triggered),
                (!is_stop(order_type)).then(|| (
                    OrderField::Trigger,
                    "--flag applies only to SL, SL-M and cover orders".to_string()
                ))
            );

            let mut protected = order(order_type);
            protected.market_protection = Some(10.0);
            assert_eq!(
                refusal(Variety::Regular, &protected),
                (!needs_protection(order_type)).then(|| (
                    OrderField::Protection,
                    "market protection applies only to MARKET and SL-M orders".to_string()
                ))
            );
        }

        let mut zeroes = order(OrderType::Limit);
        zeroes.trigger_price = Some(0.0);
        assert_eq!(refusal(Variety::Regular, &zeroes), None);

        // The exit of a cover order has a trigger, whatever its entry.
        for order_type in [OrderType::Limit, OrderType::Market] {
            let mut cover = order(order_type);
            cover.trigger_price = Some(90.0);
            assert_eq!(refusal(Variety::Co, &cover), None);
        }
    }

    #[test]
    fn a_modify_refuses_a_value_the_type_does_not_use_when_the_type_is_known() {
        let mut params = OrderParams::new();
        params.trigger_price = Some(90.0);
        let open = |order_type| {
            Some(Existing {
                exchange: Exchange::Nse,
                order_type,
                transaction_type: TransactionType::Sell,
            })
        };
        let field = |variety, params: &OrderParams, existing| {
            check_modify(variety, params, existing)
                .err()
                .map(|issue| issue.field)
        };
        assert_eq!(field(Variety::Regular, &params, None), None);
        assert_eq!(field(Variety::Regular, &params, open(OrderType::SlM)), None);
        assert_eq!(
            field(Variety::Regular, &params, open(OrderType::Limit)),
            Some(OrderField::Trigger)
        );
        assert_eq!(field(Variety::Co, &params, open(OrderType::Limit)), None);

        // No type takes both, so the open order need not be known.
        let mut both = OrderParams::new();
        both.price = Some(100.0);
        assert_eq!(field(Variety::Regular, &both, None), None);
        both.market_protection = Some(-1.0);
        assert_eq!(
            field(Variety::Regular, &both, None),
            Some(OrderField::Protection)
        );

        // The new type decides, not the one the order has now.
        params.order_type = Some(OrderType::Limit);
        params.price = Some(100.0);
        assert_eq!(
            field(Variety::Regular, &params, open(OrderType::Sl)),
            Some(OrderField::Trigger)
        );
        params.trigger_price = None;
        params.market_protection = Some(5.0);
        assert_eq!(
            field(Variety::Regular, &params, None),
            Some(OrderField::Protection)
        );
    }

    #[test]
    fn a_stop_market_order_has_no_price_to_pass() {
        let params = OrderParams::new()
            .exchange(Exchange::Nse)
            .transaction_type(TransactionType::Buy)
            .order_type(OrderType::SlM)
            .trigger_price(1510.0)
            .market_protection(-1.0);
        assert_eq!(check_place(Variety::Regular, &params), Ok(()));
    }

    #[test]
    fn a_modified_sl_order_keeps_its_trigger_on_the_side_of_the_open_order() {
        let open = |order_type, transaction_type| {
            Some(Existing {
                exchange: Exchange::Nse,
                order_type,
                transaction_type,
            })
        };
        let check = |params: &OrderParams, existing| {
            check_modify(Variety::Regular, params, existing)
                .err()
                .map(|issue| issue.message("trigger price"))
        };
        let into_sl = OrderParams::new()
            .order_type(OrderType::Sl)
            .price(100.0)
            .trigger_price(101.0);
        assert_eq!(
            check(&into_sl, open(OrderType::Limit, TransactionType::Buy)),
            Some("trigger price cannot be higher than the price of a BUY SL order".into())
        );
        assert_eq!(
            check(&into_sl, open(OrderType::Limit, TransactionType::Sell)),
            None
        );
        let reprice = OrderParams::new().price(100.0).trigger_price(99.0);
        assert_eq!(
            check(&reprice, open(OrderType::Sl, TransactionType::Sell)),
            Some("trigger price cannot be lower than the price of a SELL SL order".into())
        );
        assert_eq!(
            check(&reprice, None),
            None,
            "the side of an unknown order is unknown"
        );
    }
}
