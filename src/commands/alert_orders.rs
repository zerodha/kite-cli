//! The orders of an alert-to-order (ATO) alert, as the CLI takes them.

use crate::instruments::{Instrument, InstrumentStore};
use crate::tui::alerts::{AtoBasketDraft, DraftKey, validate_item};
use crate::tui::ticks;
use crate::util::read_json_file;
use anyhow::{Context, Result, bail};
use kiteconnect::{Alert, BasketOrderParams, Quote, ticker::Tick};
use serde::Deserialize;
use std::path::Path;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OrderInput {
    exchange: String,
    tradingsymbol: String,
    transaction_type: String,
    quantity: u32,
    product: String,
    order_type: String,
    price: Option<f64>,
    trigger_price: Option<f64>,
    validity: Option<String>,
    validity_ttl: Option<u32>,
}

impl OrderInput {
    fn validated(&self, instrument: &Instrument) -> Result<BasketOrderParams> {
        if instrument.is_index() {
            bail!("indices are not tradable");
        }
        let side = self.transaction_type.to_ascii_uppercase();
        if !matches!(side.as_str(), "BUY" | "SELL") {
            bail!("transaction_type must be BUY or SELL");
        }
        let order_type = self.order_type.to_ascii_uppercase();
        let validity = self
            .validity
            .as_deref()
            .unwrap_or("DAY")
            .to_ascii_uppercase();
        // A value the order would ignore is a mistake in the order, not a detail.
        if order_type == "MARKET" && self.price.is_some_and(|price| price != 0.0) {
            bail!("a MARKET order takes no price");
        }
        if order_type != "SL" && self.trigger_price.is_some_and(|trigger| trigger != 0.0) {
            bail!("only an SL order takes a trigger_price");
        }
        if validity != "TTL" && self.validity_ttl.is_some_and(|ttl| ttl != 0) {
            bail!("validity_ttl needs validity TTL");
        }
        let text = |value: Option<f64>| value.map(|value| value.to_string()).unwrap_or_default();
        validate_item(
            &instrument.exchange,
            instrument.instrument_token,
            &side,
            &self.product.to_ascii_uppercase(),
            &order_type,
            &validity,
            &self.validity_ttl.unwrap_or_default().to_string(),
            &self.quantity.to_string(),
            &text(self.price),
            &text(self.trigger_price),
            instrument.lot_size,
            instrument.tick_size,
            // The instrument list has 0 where there is no limit.
            instrument.freeze_quantity.filter(|freeze| *freeze > 0),
        )
        .map_err(|issue| anyhow::Error::msg(issue.message))
    }
}

/// Adds the orders of `--order` or `--orders-file` to `draft`.
///
/// # Errors
/// Returns which order Kite would not take, and why.
pub(super) fn add(
    draft: &mut AtoBasketDraft,
    inline: &[String],
    file: Option<&Path>,
    store: &InstrumentStore,
) -> Result<()> {
    // Read straight into the fields: a JSON value would drop one of two equal keys.
    let orders: Vec<OrderInput> = match file {
        Some(path) => read_json_file(path)?,
        None => inline
            .iter()
            .enumerate()
            .map(|(index, order)| {
                serde_json::from_str(order).with_context(|| format!("order {}", index + 1))
            })
            .collect::<Result<_>>()?,
    };
    if orders.is_empty() {
        bail!("an ATO alert needs at least one order");
    }
    for (index, order) in orders.iter().enumerate() {
        add_one(draft, order, store).with_context(|| format!("order {}", index + 1))?;
    }
    Ok(())
}

fn add_one(draft: &mut AtoBasketDraft, order: &OrderInput, store: &InstrumentStore) -> Result<()> {
    let requested = format!("{}:{}", order.exchange, order.tradingsymbol);
    let instrument = super::find_instrument(store, &requested)?;
    let params = order.validated(instrument)?;
    draft
        .push(
            instrument.exchange.clone(),
            instrument.tradingsymbol.clone(),
            instrument.instrument_token,
            params,
        )
        .map_err(anyhow::Error::msg)
}

/// The saved orders of an ATO alert.
///
/// # Errors
/// Returns an error if Kite left the orders out, or what a change to them needs.
pub(super) fn saved(alert: &Alert) -> Result<AtoBasketDraft> {
    let basket = alert
        .basket
        .as_ref()
        .filter(|basket| !basket.items.is_empty())
        .context("Kite did not send this alert's orders; change it on Kite")?;
    let draft = AtoBasketDraft::from_fetched(&basket.items);
    if draft
        .items()
        .iter()
        .any(|item| item.key == DraftKey::Server(0))
    {
        bail!("Kite sent an order of this alert without its ID; change it on Kite");
    }
    Ok(draft)
}

/// The fields of a quote that an alert can compare. Kite sends 0 for a price it
/// does not have, and for every quantity of an index.
pub(super) fn tick(quote: &Quote, is_index: bool) -> Tick {
    let count = |value: Option<i64>| value.and_then(|value| u64::try_from(value).ok());
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "open interest is a whole count that is never negative"
    )]
    let interest = |value: Option<f64>| value.map(|value| value as u64);
    let mut tick = Tick::default();
    tick.last_price = Some(quote.last_price);
    tick.open = Some(quote.ohlc.open);
    tick.high = Some(quote.ohlc.high);
    tick.low = Some(quote.ohlc.low);
    tick.close = Some(quote.ohlc.close);
    ticks::discard_zero_prices(&mut tick);
    tick.is_index = is_index;
    if is_index {
        return tick;
    }
    tick.last_quantity = quote
        .last_quantity
        .and_then(|value| u32::try_from(value).ok());
    tick.average_price = quote.average_price.filter(|price| *price != 0.0);
    tick.volume = count(quote.volume);
    tick.buy_quantity = count(quote.buy_quantity);
    tick.sell_quantity = count(quote.sell_quantity);
    tick.oi = interest(quote.oi);
    tick.oi_day_high = interest(quote.oi_day_high);
    tick.oi_day_low = interest(quote.oi_day_low);
    tick
}
