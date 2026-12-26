use super::send_unless_dry_run;
use crate::app::output::Output;
use crate::app::render::{self, Cell, Col, Doc, Table};
use crate::app::runtime::Runtime;
use crate::cli::PortfolioCommands;
use crate::instruments;
use crate::positions::PositionGrouping;
use crate::util::wire_value;
use anyhow::Result;

pub async fn handle(rt: &Runtime, command: PortfolioCommands) -> Result<Output> {
    match command {
        PortfolioCommands::Summary => summary(rt).await,
        PortfolioCommands::Holdings(args) => {
            let mut value = rt.with_session(|api| api.holdings().raw()).await?;
            if args.mtf
                && let Some(rows) = value.as_array_mut()
            {
                rows.retain(has_mtf_shares);
            }
            Ok(Output::view(value, move |value, doc| {
                holdings(value, args.mtf, doc);
            }))
        }
        PortfolioCommands::Positions(args) => {
            positions(rt, args.group_by, args.include_groups).await
        }
        PortfolioCommands::Authorise => {
            let profile = rt
                .with_session(|api| api.full_profile().into_future())
                .await?;
            anyhow::ensure!(
                crate::tui::data::profile_requires_holdings_authorisation(&profile),
                "CDSL authorisation is not required for this account"
            );
            let url = rt
                .with_session(|api| async move {
                    crate::app_api::portfolio::authorise_holdings(&api).await
                })
                .await?;
            Ok(Output::view(
                serde_json::json!({ "url": url }),
                |value, doc| {
                    doc.line(vec![value["url"].as_str().unwrap_or_default().into()]);
                    doc.hint("open this link in a browser and enter your CDSL TPIN and OTP there");
                },
            ))
        }
        PortfolioCommands::Auctions => {
            let value = rt
                .with_session(|api| api.auction_instruments().raw())
                .await?;
            Ok(Output::view(value, auctions))
        }
        PortfolioCommands::Convert(args) => {
            let params = kiteconnect::ConvertPositionParams::new(
                wire_value(&args.exchange)?,
                args.tradingsymbol,
                wire_value(&args.old_product)?,
                wire_value(&args.new_product)?,
                wire_value(&args.position_type)?,
                wire_value(&args.transaction_type)?,
                args.quantity,
            );
            send_unless_dry_run(
                rt,
                &args.confirm,
                |api| api.convert_position(params.clone()),
                "convert the position",
                "Position conversion submitted",
            )
            .await
        }
    }
}

async fn positions(
    rt: &Runtime,
    group_by: Option<PositionGrouping>,
    include_groups: bool,
) -> Result<Output> {
    anyhow::ensure!(
        !include_groups || rt.json,
        "--include-groups requires --json"
    );
    let mut value = rt.with_session(|api| api.positions().raw()).await?;
    let has_rows = ["net", "day"]
        .iter()
        .any(|key| value[key].as_array().is_some_and(|rows| !rows.is_empty()));
    if include_groups && let Some(grouping) = group_by {
        anyhow::ensure!(
            value["net"].is_array() && value["day"].is_array(),
            "invalid position arrays"
        );
        value["groups"] = if has_rows {
            let store = instruments::load(&rt.app_uuid()?)
                .await
                .map_err(anyhow::Error::msg)?;
            render::grouped_positions(&value, &store, grouping)
        } else {
            serde_json::json!({"net":[],"day":[]})
        };
        return Ok(Output::Json(value));
    }
    let Some(grouping) = group_by.filter(|_| !rt.json && has_rows) else {
        return Ok(Output::view(value, |value, doc| {
            render::positions(value, None, doc);
        }));
    };
    let store = instruments::load(&rt.app_uuid()?).await;
    Ok(Output::view(value, move |value, doc| match store {
        Ok(store) => render::positions(value, Some((&store, grouping)), doc),
        Err(err) => {
            render::positions(value, None, doc);
            doc.warn(&format!("positions are not grouped: {err}"));
        }
    }))
}

fn auctions(value: &serde_json::Value, doc: &mut Doc) {
    render::records(
        value,
        &[
            "auction_number",
            "exchange",
            "tradingsymbol",
            "quantity",
            "average_price",
            "last_price",
            "pnl",
        ],
        doc,
    );
}

/// Kite Web's MTF filter also lists a holding whose MTF shares were all sold today.
fn has_mtf_shares(row: &serde_json::Value) -> bool {
    ["quantity", "used_quantity"]
        .iter()
        .any(|key| row["mtf"][key].as_f64().is_some_and(|shares| shares > 0.0))
}

#[expect(
    clippy::cast_precision_loss,
    reason = "holding calculations use f64 quantities as the TUI does"
)]
fn holdings(value: &serde_json::Value, mtf: bool, doc: &mut Doc) {
    use crate::tui::data::{
        holding_has_pnl, holding_live_day_pnl, holding_live_pnl, holding_mtf_part,
        holding_total_quantity,
    };
    let Some(rows) = value.as_array().filter(|rows| !rows.is_empty()) else {
        doc.empty(if mtf {
            "No MTF holdings."
        } else {
            "No holdings."
        });
        return;
    };
    let mut table = Table::new(vec![
        Col::text("INSTRUMENT"),
        Col::number("QTY"),
        Col::decimal("AVG").drop(1),
        Col::decimal("LTP"),
        Col::decimal("CUR VALUE"),
        Col::decimal("P&L"),
        Col::decimal("NET CHG").drop(3),
        Col::decimal("DAY CHG").drop(2),
    ]);
    let (mut invested, mut current, mut day_pnl, mut previous) = (0.0, 0.0, 0.0, 0.0);
    let mut excluded = 0;
    for row in rows {
        let holding = serde_json::from_value::<kiteconnect::Holding>(row.clone())
            .ok()
            .and_then(|holding| {
                if mtf {
                    holding_mtf_part(&holding)
                } else {
                    Some(holding)
                }
            });
        let quantity = holding.as_ref().map(holding_total_quantity);
        let values = holding
            .as_ref()
            .filter(|holding| holding_has_pnl(holding, None))
            .map(|holding| {
                let quantity = holding_total_quantity(holding) as f64;
                let cost = holding.average_price * quantity;
                let value = holding.last_price * quantity;
                let pnl = holding_live_pnl(holding, None);
                let day = holding_live_day_pnl(holding, None);
                invested += cost;
                current += value;
                day_pnl += day;
                previous += value - day;
                (cost, value, pnl)
            });
        if values.is_none() {
            excluded += 1;
        }
        table.row(vec![
            render::instrument(row).into(),
            quantity.map_or_else(|| "–".into(), render::qty),
            holding.as_ref().map_or_else(
                || render::price_field(if mtf { &row["mtf"] } else { row }, "average_price"),
                |holding| render::price(holding.average_price, ""),
            ),
            render::price_field(row, "last_price"),
            values.map_or_else(|| "–".into(), |(_, value, _)| render::price(value, "")),
            values.map_or_else(|| "–".into(), |(_, _, pnl)| render::change(pnl)),
            values.filter(|(cost, _, _)| *cost > 0.0).map_or_else(
                || "–".into(),
                |(cost, _, pnl)| render::change_pct(pnl / cost * 100.0),
            ),
            row["day_change_percentage"]
                .as_f64()
                .map_or_else(|| "–".into(), render::change_pct),
        ]);
    }
    table.total(vec![
        "Total".into(),
        "".into(),
        "".into(),
        "".into(),
        render::price(current, ""),
        render::change(current - invested),
        if invested > 0.0 {
            render::change_pct((current - invested) / invested * 100.0)
        } else {
            "–".into()
        },
        if previous > 0.0 {
            render::change_pct(day_pnl / previous * 100.0)
        } else {
            "–".into()
        },
    ]);
    doc.table(table).blank();
    holdings_summary(doc, invested, current, day_pnl);
    if excluded > 0 {
        doc.warn(&format!(
            "excluded {excluded} incomplete, discrepant or unpriced holdings from totals"
        ));
    }
}

fn holdings_summary(doc: &mut Doc, invested: f64, current: f64, day_pnl: f64) {
    let mut day = render::change(day_pnl);
    day.text
        .insert(usize::from(day.text.starts_with(['+', '-'])), '₹');
    doc.line(vec![
        Cell::from(format!(
            "Invested {} · Current {} · Day's P&L",
            render::rupees(invested),
            render::rupees(current)
        )),
        day,
    ]);
}

async fn summary(rt: &Runtime) -> Result<Output> {
    use crate::tui::data::{checked_holding_quantity, holding_has_pnl, holding_live_day_pnl};
    use anyhow::Context;
    use serde_json::json;

    // The four requests run at once. A failure is reported in this order, as
    // when they ran one after another.
    let (holdings, positions, orders, margins) = tokio::join!(
        rt.with_session(|api| api.holdings().raw()),
        rt.with_session(|api| api.positions().raw()),
        rt.with_session(|api| api.orders().raw()),
        rt.with_session(|api| api.margins().raw()),
    );
    let (holdings, positions, orders, margins) = (holdings?, positions?, orders?, margins?);
    let equity = &margins["equity"];
    let available = equity["available"]["live_balance"]
        .as_f64()
        .or_else(|| equity["net"].as_f64())
        .context("missing equity margin")?;
    let net = positions["net"]
        .as_array()
        .context("missing net positions")?;
    let mut open = 0;
    for row in net {
        if row["quantity"]
            .as_i64()
            .context("invalid position quantity")?
            != 0
        {
            open += 1;
        }
    }
    let mut pending = 0;
    for order in orders.as_array().context("invalid order book")? {
        let status = order["status"].as_str().context("missing order status")?;
        if crate::orders::is_open_status(status) {
            pending += 1;
        }
    }
    let rows = holdings.as_array().context("invalid holdings")?;
    let (mut invested, mut current, mut day) = (0.0, 0.0, 0.0);
    let mut movers = Vec::new();
    for row in rows {
        let Ok(h) = serde_json::from_value::<kiteconnect::Holding>(row.clone()) else {
            continue;
        };
        if !holding_has_pnl(&h, None) {
            continue;
        }
        #[expect(clippy::cast_precision_loss, reason = "same valuation as holdings")]
        let qty = checked_holding_quantity(&h).context("holding quantity out of range")? as f64;
        invested += qty * h.average_price;
        current += qty * h.last_price;
        let change = holding_live_day_pnl(&h, None);
        day += change;
        movers.push((render::instrument(row), change));
    }
    anyhow::ensure!(
        invested.is_finite()
            && current.is_finite()
            && day.is_finite()
            && (current - invested).is_finite(),
        "holding totals out of range"
    );
    movers.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mover = |(name, pnl): &(String, f64)| json!({"instrument":name,"day_pnl":pnl});
    let gainers = movers
        .iter()
        .rev()
        .take_while(|m| m.1 > 0.0)
        .take(3)
        .map(mover)
        .collect::<Vec<_>>();
    let losers = movers
        .iter()
        .take_while(|m| m.1 < 0.0)
        .take(3)
        .map(mover)
        .collect::<Vec<_>>();
    let value = json!({
        "holdings": {
            "invested": invested,
            "current": current,
            "unrealised_pnl": current - invested,
            "day_pnl": day,
            "excluded": rows.len() - movers.len(),
            "gainers": gainers,
            "losers": losers
        },
        "available_equity_margin": available,
        "open_positions": open,
        "pending_orders": pending
    });
    Ok(Output::view(value, summary_view))
}

fn summary_view(value: &serde_json::Value, doc: &mut Doc) {
    let h = &value["holdings"];
    doc.title("Equity holdings");
    holdings_summary(
        doc,
        render::f(h, "invested"),
        render::f(h, "current"),
        render::f(h, "day_pnl"),
    );
    doc.fields(vec![
        (
            "Unrealised P&L",
            render::change(render::f(h, "unrealised_pnl")),
        ),
        (
            "Available equity margin",
            render::rupees(render::f(value, "available_equity_margin")).into(),
        ),
        ("Open positions", render::field(value, "open_positions")),
        ("Pending orders", render::field(value, "pending_orders")),
    ]);
    if h["excluded"] != 0 {
        doc.warn(&format!(
            "Excluded {} incomplete, discrepant or unpriced holdings",
            h["excluded"]
        ));
    }
    for (key, title) in [("gainers", "Top gainers"), ("losers", "Top losers")] {
        if let Some(rows) = h[key].as_array().filter(|r| !r.is_empty()) {
            doc.blank().title(title).fields(
                rows.iter()
                    .map(|row| {
                        (
                            render::s(row, "instrument"),
                            render::change(render::f(row, "day_pnl")),
                        )
                    })
                    .collect(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mockup_totals_use_unrounded_costs() {
        let mut fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../mock_responses/holdings.json")).unwrap();
        fixture["data"][0]["mtf"]["quantity"] = serde_json::json!(0);
        let mut doc = Doc::default();
        holdings(&fixture["data"], false, &mut doc);
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        doc.write(
            &mut stdout,
            render::Term::default(),
            &mut stderr,
            render::Term::default(),
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(stdout).unwrap(),
            "INSTRUMENT  QTY     AVG     LTP  CUR VALUE      P&L   NET CHG  DAY CHG\nNSE:AARON     1  161.00  352.95     352.95  +191.95  +119.22%   +0.17%\nBSE:SBIN     16  801.78  762.45  12,199.20  -629.30    -4.91%   -0.52%\n──────────────────────────────────────────────────────────────────────\nTotal                            12,552.15  -437.35    -3.37%   -0.50%\n\nInvested ₹12,989.50 · Current ₹12,552.15 · Day's P&L -₹62.60\n"
        );
        assert_eq!(stderr, b"");
    }
}
