use crate::app::{
    output::{self, Output},
    render::{self, Col, Doc, Table},
    runtime::Runtime,
};
use crate::cli::OptionsCommands;
use crate::instruments::{self, OptionChain, OptionLeg};
use crate::tui::format::today_ist;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{self, Write},
    time::Duration,
};

pub(super) async fn handle(rt: &Runtime, command: OptionsCommands) -> Result<Output> {
    let OptionsCommands::Chain {
        underlying,
        expiry,
        strikes,
        watch,
    } = command;
    match chain(rt, &underlying, &expiry, strikes, watch).await {
        // Watch mode promises one JSON object per line, errors included.
        Err(error) if watch && rt.json && !is_broken_pipe(&error) => {
            writeln!(io::stdout().lock(), "{}", output::error_payload(&error))?;
            Ok(Output::Failed)
        }
        result => result,
    }
}

fn is_broken_pipe(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<io::Error>()
        .is_some_and(|error| error.kind() == io::ErrorKind::BrokenPipe)
}

async fn chain(
    rt: &Runtime,
    underlying: &str,
    expiry: &str,
    strikes: u8,
    watch: bool,
) -> Result<Output> {
    let name = underlying.trim().to_ascii_uppercase();
    let today = today_ist();
    let store = instruments::load(&rt.app_uuid()?)
        .await
        .map_err(anyhow::Error::msg)?;
    let exact = (!expiry.eq_ignore_ascii_case("nearest")).then_some(expiry);
    let chain = store.option_chain(&name, exact, &today);
    let selected = chain
        .expiry
        .as_deref()
        .context("no options found for this underlying")?;
    ensure!(
        selected >= today.as_str() && exact.is_none_or(|e| e == selected),
        "requested expiry unavailable or expired"
    );
    let exchange = chain
        .rows
        .iter()
        .flat_map(|r| [&r.call, &r.put])
        .flatten()
        .next()
        .context("empty chain")?
        .exchange
        .as_str();
    let cash = match exchange {
        "NFO" => "NSE",
        "BFO" => "BSE",
        _ => anyhow::bail!("only NFO and BFO equity and index chains are supported"),
    };
    ensure!(
        chain
            .rows
            .iter()
            .flat_map(|r| [&r.call, &r.put])
            .flatten()
            .all(|l| l.exchange == exchange),
        "ambiguous option exchange"
    );
    let symbol = match (cash, name.as_str()) {
        ("BSE", "SENSEX50") => "SNSX50",
        _ => instruments::index_symbol(&name).unwrap_or(&name),
    };
    let spot_key = format!("{cash}:{symbol}");
    let mut last_oi = HashMap::new();
    loop {
        ensure!(
            today_ist() == today,
            "trading date changed, restart the chain"
        );
        let request = snapshot(rt, &chain, &spot_key, usize::from(strikes), &mut last_oi);
        let value = tokio::select! {
            result = tokio::signal::ctrl_c(), if watch => { result?; return Ok(Output::None) },
            response = request => response?,
        };
        if !watch {
            return Ok(Output::view(value, view));
        }
        if rt.json {
            writeln!(io::stdout().lock(), "{value}")?;
        } else {
            output::print(Output::view(value, view), false)?;
        }
        tokio::select! {
            result = tokio::signal::ctrl_c() => { result?; return Ok(Output::None) },
            () = tokio::time::sleep(Duration::from_secs(5)) => {}
        }
    }
}

fn key(leg: &OptionLeg) -> String {
    format!("{}:{}", leg.exchange, leg.tradingsymbol)
}

async fn snapshot(
    rt: &Runtime,
    chain: &OptionChain,
    spot_key: &str,
    width: usize,
    last_oi: &mut HashMap<u32, f64>,
) -> Result<Value> {
    let prices = rt.with_session(|api| api.ltp(&[spot_key]).raw()).await?;
    // LTP and full quotes share the one-request-per-second quote budget.
    let next_quote = tokio::time::Instant::now() + Duration::from_secs(1);
    let spot = prices[spot_key]["last_price"]
        .as_f64()
        .filter(|p| *p > 0.0)
        .context("spot price unavailable")?;
    let atm = chain
        .rows
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (a.strike - spot).abs().total_cmp(&(b.strike - spot).abs()))
        .context("empty chain")?
        .0;
    let start = atm.saturating_sub(width);
    let window = &chain.rows[start..(atm + width + 1).min(chain.rows.len())];
    let keys: Vec<_> = window
        .iter()
        .flat_map(|r| [&r.call, &r.put])
        .flatten()
        .map(key)
        .collect();
    let refs: Vec<_> = keys.iter().map(String::as_str).collect();
    tokio::time::sleep_until(next_quote).await;
    let quotes = rt.with_session(|api| api.quote(&refs).raw()).await?;
    ensure!(
        keys.iter().any(|k| quotes[k].is_object()),
        "no option quotes available"
    );
    let mut leg = |l: &OptionLeg| {
        let symbol = key(l);
        let q = &quotes[&symbol];
        let oi = q["oi"].as_f64().filter(|v| v.is_finite() && *v >= 0.0);
        let delta = oi.and_then(|v| {
            let previous = last_oi.insert(l.instrument_token, v);
            previous.map(|old| v - old)
        });
        let best = |side: &str| q["depth"][side][0]["price"].as_f64().filter(|v| *v > 0.0);
        let (bid, ask) = (best("buy"), best("sell"));
        json!({
            "instrument": symbol,
            "last_price": q["last_price"].as_f64(),
            "volume": q["volume"].as_u64(),
            "oi": oi,
            "oi_change": delta,
            "bid": bid,
            "ask": ask,
            "spread": bid.zip(ask).map(|(b,a)| a-b)
        })
    };
    let rows: Vec<_> = window
        .iter()
        .enumerate()
        .map(|(i, row)| {
            json!({
                "strike": row.strike,
                "atm": i + start == atm,
                "call": row.call.as_ref().map(&mut leg),
                "put": row.put.as_ref().map(&mut leg)
            })
        })
        .collect();
    let sum = |side: &str| {
        rows.iter()
            .map(|r| r[side]["oi"].as_f64())
            .sum::<Option<f64>>()
    };
    let pcr = sum("call")
        .filter(|c| *c > 0.0)
        .zip(sum("put"))
        .map(|(c, p)| p / c);
    Ok(
        json!({"underlying":chain.underlying,"expiry":chain.expiry,"spot":spot,"window_pcr":pcr,"rows":rows}),
    )
}

fn oi_cell(leg: &Value, field: &str) -> render::Cell {
    leg[field]
        .as_f64()
        .map_or_else(|| "–".into(), |v| v.to_string().into())
}

fn view(value: &Value, doc: &mut Doc) {
    doc.title(&format!(
        "{} · {} · Spot {:.2} · Window PCR {}",
        render::s(value, "underlying"),
        render::s(value, "expiry"),
        render::f(value, "spot"),
        value["window_pcr"]
            .as_f64()
            .map_or_else(|| "–".into(), |v| format!("{v:.3}"))
    ));
    let mut table = Table::new(vec![
        Col::number("CE VOL").drop(2),
        Col::decimal("SPREAD").drop(1),
        Col::number("ΔOI").drop(3),
        Col::number("CE OI"),
        Col::decimal("CE LTP"),
        Col::text("STRIKE"),
        Col::decimal("PE LTP"),
        Col::number("PE OI"),
        Col::number("ΔOI").drop(3),
        Col::decimal("SPREAD").drop(1),
        Col::number("PE VOL").drop(2),
    ]);
    for row in value["rows"].as_array().into_iter().flatten() {
        let c = &row["call"];
        let p = &row["put"];
        let strike = format!(
            "{}{}",
            if row["atm"] == true { "* " } else { "" },
            render::f(row, "strike")
        );
        table.row(vec![
            render::field(c, "volume"),
            render::price_field(c, "spread"),
            oi_cell(c, "oi_change"),
            oi_cell(c, "oi"),
            render::price_field(c, "last_price"),
            strike.into(),
            render::price_field(p, "last_price"),
            oi_cell(p, "oi"),
            oi_cell(p, "oi_change"),
            render::price_field(p, "spread"),
            render::field(p, "volume"),
        ]);
    }
    doc.table(table)
        .hint("* ATM · ΔOI since previous observation");
}
