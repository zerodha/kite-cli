use super::{alert_orders, send_unless_dry_run};
use crate::app::output::Output;
use crate::app::render;
use crate::app::runtime::Runtime;
use crate::cli::{AlertWriteArgs, AlertsCommands};
use crate::instruments::InstrumentStore;
use crate::tui::alerts::{
    AtoBasketDraft, AtoReview, Attribute, Operator, ato_ineligible_reason, lhs_matches,
    refuse_true_condition, validate_level, validate_name,
};
use crate::util::wire_value;
use anyhow::{Context, Result, bail};
use kiteconnect::{Alert, AlertParams, AlertRhsType, AlertStatus, AlertType, Request};
use std::collections::HashMap;
use std::future::IntoFuture;

pub async fn handle(rt: &Runtime, command: AlertsCommands) -> Result<Output> {
    let enabling = matches!(&command, AlertsCommands::Enable { .. });
    let value = match command {
        AlertsCommands::List { status } => {
            let filters: HashMap<_, _> = status
                .map(|status| ("status".into(), status))
                .into_iter()
                .collect();
            rt.with_session(|api| api.alerts(&filters).raw()).await?
        }
        AlertsCommands::Get { uuid } => rt.with_session(|api| api.alert(&uuid).raw()).await?,
        AlertsCommands::History { uuid } => {
            let value = rt
                .with_session(|api| api.alert_history(&uuid).raw())
                .await?;
            return Ok(Output::view(value, |value, doc| {
                render::records(value, &["created_at", "condition", "type", "uuid"], doc);
            }));
        }
        AlertsCommands::Create(args) => {
            let write = prepare(rt, &args, None).await?;
            let output = send_unless_dry_run(
                rt,
                &args.confirm,
                |api| api.create_alert(write.params.clone()),
                "create the alert",
                "Alert submitted",
            )
            .await?;
            return Ok(write.reviewed(output, args.confirm.is_dry_run()));
        }
        AlertsCommands::Modify { uuid, write } => {
            let current = rt
                .with_session(|api| api.alert(&uuid).into_future())
                .await?;
            let confirm = &write.confirm;
            let write = prepare(rt, &write, Some(&current)).await?;
            let output = send_unless_dry_run(
                rt,
                confirm,
                |api| api.modify_alert(&uuid, write.params.clone()),
                "modify the alert",
                "Alert modification submitted",
            )
            .await?;
            return Ok(write.reviewed(output, confirm.is_dry_run()));
        }
        AlertsCommands::Delete { uuid, confirm } => {
            let request =
                Request::delete("/alerts").query(uuid.iter().map(|uuid| ("uuid", uuid.as_str())));
            return send_unless_dry_run(
                rt,
                &confirm,
                |api| api.call(request.clone()),
                "delete the alerts",
                "Alert deletion submitted",
            )
            .await;
        }
        AlertsCommands::Enable { uuid, confirm } | AlertsCommands::Disable { uuid, confirm } => {
            let status = if enabling {
                AlertStatus::Enabled
            } else {
                AlertStatus::Disabled
            };
            let current = rt
                .with_session(|api| api.alert(&uuid).into_future())
                .await?;
            validate_current(&current)?;
            // Enabling an ATO alert arms its orders, so the dry run shows them, and
            // a confirmed write is checked like a new alert.
            let review = if enabling && current.alert_type == AlertType::Ato {
                let review = AtoReview::new(&current).map_err(anyhow::Error::msg)?;
                let mut store = None;
                let unchanged = AlertWriteArgs::default();
                let mut params = condition(rt, &mut store, &unchanged, Some(&current)).await?;
                params.status = Some(AlertStatus::Enabled);
                check_ato_condition(rt, &mut store, &params, confirm.is_dry_run()).await?;
                Some(review)
            } else {
                None
            };
            let request = crate::tui::data::alert_status_request(&uuid, status, current.alert_type);
            let mut output = send_unless_dry_run(
                rt,
                &confirm,
                |api| api.call(request.clone()),
                "change the alert status",
                "Alert status change submitted",
            )
            .await?;
            if let (true, Some(review), Output::View(value, _)) =
                (confirm.is_dry_run(), review, &mut output)
            {
                value["arms"] = serde_json::json!(review);
            }
            return Ok(output);
        }
    };
    Ok(Output::view(value, render::alerts))
}

fn validate_current(alert: &Alert) -> Result<()> {
    if !matches!(alert.alert_type, AlertType::Simple | AlertType::Ato) {
        bail!("unsupported alert type: {}", alert.alert_type);
    }
    if !matches!(alert.status, AlertStatus::Enabled | AlertStatus::Disabled) {
        bail!("cannot modify an alert with status {}", alert.status);
    }
    Ok(())
}

/// A create or modify request, and what a dry run shows of its orders.
struct AlertWrite {
    params: AlertParams,
    ato: Option<AtoWrite>,
}

struct AtoWrite {
    review: AtoReview,
    /// Saved orders that this write takes out of the alert.
    removes: Vec<String>,
}

impl AlertWrite {
    fn reviewed(&self, mut output: Output, dry_run: bool) -> Output {
        if let (true, Some(ato), Output::View(value, _)) = (dry_run, &self.ato, &mut output) {
            // The orders of a disabled alert are saved, but nothing can place them.
            let key = if self.params.status == Some(AlertStatus::Enabled) {
                "arms"
            } else {
                "saves"
            };
            value[key] = serde_json::json!(ato.review);
            if !ato.removes.is_empty() {
                value["removes"] = serde_json::json!(ato.removes);
            }
        }
        output
    }
}

async fn prepare(
    rt: &Runtime,
    args: &AlertWriteArgs,
    current: Option<&Alert>,
) -> Result<AlertWrite> {
    if let Some(alert) = current {
        validate_current(alert)?;
    }
    let mut store = None;
    let mut params = condition(rt, &mut store, args, current).await?;
    let has_orders = !args.order.is_empty() || args.orders_file.is_some();
    let was_ato = current.is_some_and(|alert| alert.alert_type == AlertType::Ato);
    if !has_orders && !was_ato {
        return Ok(AlertWrite { params, ato: None });
    }

    let mut draft = match current {
        Some(alert) if was_ato => alert_orders::saved(alert)?,
        _ => AtoBasketDraft::new(),
    };
    if has_orders {
        while draft.remove(0).is_some() {}
        // An order needs today's lot and tick sizes, not those of a saved list.
        let store = store.insert(
            crate::instruments::load(&rt.app_uuid()?)
                .await
                .map_err(anyhow::Error::msg)?,
        );
        alert_orders::add(&mut draft, &args.order, args.orders_file.as_deref(), store)?;
    }
    let removes = draft
        .removed()
        .into_iter()
        .map(|item| {
            let order = item.full_summary();
            let order = order.as_deref().unwrap_or("(Kite sent no full details)");
            format!("{} {order}", item.label())
        })
        .collect();
    params.alert_type = AlertType::Ato;
    params.basket = draft.write(!was_ato);
    params.status.get_or_insert(AlertStatus::Enabled);
    if params.rhs_type != AlertRhsType::Constant {
        bail!("an ATO alert compares with a constant; pass --value");
    }
    check_ato_condition(rt, &mut store, &params, args.confirm.is_dry_run()).await?;
    let review = AtoReview::of(
        &params.lhs_exchange,
        &params.lhs_tradingsymbol,
        &format!(
            "{} {} {}",
            Attribute::label_for_wire(&params.lhs_attribute),
            params.operator,
            params.rhs_constant
        ),
        &draft,
    )
    .map_err(anyhow::Error::msg)?;
    Ok(AlertWrite {
        params,
        ato: Some(AtoWrite { review, removes }),
    })
}

/// Refuses a condition that cannot place orders, or that would place them at once.
async fn check_ato_condition(
    rt: &Runtime,
    store: &mut Option<InstrumentStore>,
    params: &AlertParams,
    dry_run: bool,
) -> Result<()> {
    let (exchange, symbol) = (&params.lhs_exchange, &params.lhs_tradingsymbol);
    if let Some(reason) = ato_ineligible_reason(exchange, symbol) {
        bail!(reason);
    }
    let attribute = attribute(&params.lhs_attribute)?;
    let operator =
        Operator::from_wire(&params.operator.to_string()).context("unsupported alert operator")?;
    let constant = params.rhs_type == AlertRhsType::Constant;
    if constant {
        validate_level(attribute, operator, params.rhs_constant, None, exchange)
            .map_err(anyhow::Error::msg)?;
    }
    if dry_run || params.status != Some(AlertStatus::Enabled) {
        return Ok(());
    }
    let mut sides = vec![(exchange, symbol, attribute)];
    if !constant {
        let (exchange, symbol) = (&params.rhs_exchange, &params.rhs_tradingsymbol);
        sides.push((exchange, symbol, self::attribute(&params.rhs_attribute)?));
    }
    let values = current_values(rt, store, &sides).await?;
    let level = values.get(1).copied().unwrap_or(params.rhs_constant);
    refuse_true_condition(attribute, operator, values[0], level, exchange)
        .map_err(anyhow::Error::msg)
}

fn attribute(wire: &str) -> Result<Attribute> {
    Attribute::from_wire(wire).with_context(|| format!("unsupported alert attribute: {wire}"))
}

/// What Kite has now for each side of a condition, from one request.
async fn current_values(
    rt: &Runtime,
    store: &mut Option<InstrumentStore>,
    sides: &[(&String, &String, Attribute)],
) -> Result<Vec<f64>> {
    let store = instruments(rt, store).await?;
    let mut found_sides = Vec::new();
    for (exchange, symbol, attribute) in sides {
        // Quotes know an index by its exchange, not by `INDICES`.
        let found = store
            .by_exact_symbol(symbol)
            .into_iter()
            .find(|found| {
                lhs_matches(
                    exchange,
                    symbol,
                    &found.exchange,
                    &found.segment,
                    &found.tradingsymbol,
                )
            })
            .with_context(|| format!("instrument not found: {exchange}:{symbol}"))?;
        found_sides.push((found.label(), found.is_index(), attribute));
    }
    let refs: Vec<&str> = found_sides.iter().map(|(key, ..)| key.as_str()).collect();
    let quotes = rt
        .with_session(|api| api.quote(&refs).into_future())
        .await
        .context("cannot check the condition against the current price")?;
    found_sides
        .iter()
        .map(|(key, is_index, attribute)| {
            let quote = quotes
                .get(key)
                .with_context(|| format!("Kite sent no quote for {key} to check the condition"))?;
            attribute
                .current_value(&alert_orders::tick(quote, *is_index))
                .with_context(|| {
                    format!(
                        "Kite has no {} for {key} now, so the condition cannot be checked",
                        attribute.label()
                    )
                })
        })
        .collect()
}

/// The name and condition of an alert, with the fields `args` leaves out from `current`.
async fn condition(
    rt: &Runtime,
    store: &mut Option<InstrumentStore>,
    args: &AlertWriteArgs,
    current: Option<&Alert>,
) -> Result<AlertParams> {
    let name = args
        .name
        .as_deref()
        .or_else(|| current.map(|alert| alert.name.as_str()))
        .context("--name is required")?;
    validate_name(name).map_err(anyhow::Error::msg)?;
    let (exchange, symbol) = if let Some(lhs) = &args.lhs {
        resolve_instrument(rt, store, lhs).await?
    } else {
        let alert = current.context("--lhs is required")?;
        (alert.lhs_exchange.clone(), alert.lhs_tradingsymbol.clone())
    };
    let attribute = args
        .attribute
        .as_deref()
        .or_else(|| current.map(|alert| alert.lhs_attribute.as_str()))
        .unwrap_or("LastTradedPrice");
    let operator = args
        .operator
        .as_deref()
        .or_else(|| current.map(|alert| alert.operator.as_str()))
        .context("--operator is required")?;
    let mut params = AlertParams::new(
        name,
        AlertType::Simple,
        exchange,
        symbol,
        attribute,
        wire_value(operator).context("unsupported alert operator")?,
        AlertRhsType::Constant,
    );
    params.status = current.map(|alert| alert.status);
    if let Some(value) = args.value {
        return Ok(params.rhs_constant(value));
    }
    if let Some(rhs) = &args.rhs {
        let (exchange, symbol) = resolve_instrument(rt, store, rhs).await?;
        return Ok(params.rhs_instrument(
            exchange,
            symbol,
            args.rhs_attribute
                .as_deref()
                .or_else(|| {
                    current
                        .filter(|alert| alert.rhs_type == "instrument")
                        .and_then(|alert| stored(alert.rhs_attribute.as_deref()))
                })
                .unwrap_or("LastTradedPrice"),
        ));
    }
    let alert = current.context("one of --value or --rhs is required")?;
    match alert.rhs_type.as_str() {
        "constant" => {
            if args.rhs_attribute.is_some() {
                bail!("--rhs-attribute requires an instrument condition; pass --rhs");
            }
            Ok(params.rhs_constant(alert.rhs_constant))
        }
        "instrument" => Ok(params.rhs_instrument(
            stored(alert.rhs_exchange.as_deref())
                .context("stored alert has no right-hand exchange")?,
            stored(alert.rhs_tradingsymbol.as_deref())
                .context("stored alert has no right-hand symbol")?,
            args.rhs_attribute
                .as_deref()
                .or(stored(alert.rhs_attribute.as_deref()))
                .context("stored alert has no right-hand attribute")?,
        )),
        other => bail!("unsupported right-hand condition type: {other}"),
    }
}

/// Kite sends empty strings, not nulls, for unset right-hand fields.
fn stored(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.is_empty())
}

/// Loads the instrument master on demand and shares the store between lookups.
async fn instruments<'a>(
    rt: &Runtime,
    store: &'a mut Option<InstrumentStore>,
) -> Result<&'a InstrumentStore> {
    if store.is_none() {
        *store = Some(super::instrument_list(rt).await?);
    }
    store.as_ref().context("instruments are not loaded")
}

async fn resolve_instrument(
    rt: &Runtime,
    store: &mut Option<InstrumentStore>,
    requested: &str,
) -> Result<(String, String)> {
    super::split_instrument(requested)?;
    let instrument = super::find_instrument(instruments(rt, store).await?, requested)?;
    let exchange = if instrument.is_index() {
        "INDICES"
    } else {
        &instrument.exchange
    };
    Ok((exchange.into(), instrument.tradingsymbol.clone()))
}
