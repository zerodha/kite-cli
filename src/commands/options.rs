use crate::app::{
    output::{self, Output},
    render::{self, Col, Doc, Table},
    runtime::Runtime,
};
use crate::cli::OptionsCommands;
use crate::instruments::{self, OptionChain, OptionLeg, OptionRow};
use crate::tui::format::today_ist;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{self, Write},
    ops::Range,
    time::Duration,
};

/// The most instruments one quote request takes.
const MAX_QUOTES: usize = 500;
/// Strikes quoted past each side of the window while watching, so that a move
/// in spot rarely needs a second request.
const SPARE_STRIKES: usize = 5;

/// What the last snapshot of a chain showed.
#[derive(Default)]
struct Seen {
    atm: Option<usize>,
    oi: HashMap<u32, f64>,
}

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
    let chain = store.option_chain(&name, None, exact, &today);
    let selected = chain
        .expiry
        .as_deref()
        .context("no options found for this underlying")?;
    ensure!(
        selected >= today.as_str() && exact.is_none_or(|e| e == selected),
        "requested expiry unavailable or expired"
    );
    let cash = match chain.exchange.as_str() {
        "NFO" => "NSE",
        "BFO" => "BSE",
        _ => anyhow::bail!("only NFO and BFO equity and index chains are supported"),
    };
    let symbol = match (cash, name.as_str()) {
        ("BSE", "SENSEX50") => "SNSX50",
        _ => instruments::index_symbol(&name).unwrap_or(&name),
    };
    let spot_key = format!("{cash}:{symbol}");
    let mut seen = Seen::default();
    loop {
        ensure!(
            today_ist() == today,
            "trading date changed, restart the chain"
        );
        let request = snapshot(rt, &chain, &spot_key, usize::from(strikes), &mut seen);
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

/// The strikes within `reach` of `at`.
fn around(at: usize, reach: usize, strikes: usize) -> Range<usize> {
    at.saturating_sub(reach)..(at + reach + 1).min(strikes)
}

/// The strikes to quote along with spot. Before the first snapshot spot is
/// unknown, so this is the whole chain, or the middle of one too long for a
/// single request.
fn strikes_to_quote(atm: Option<usize>, width: usize, strikes: usize) -> Range<usize> {
    if let Some(atm) = atm {
        return around(atm, width + SPARE_STRIKES, strikes);
    }
    let most = (MAX_QUOTES - 1) / 2;
    let start = strikes.saturating_sub(most) / 2;
    start..(start + most).min(strikes)
}

fn legs(rows: &[OptionRow]) -> impl Iterator<Item = &OptionLeg> {
    rows.iter().flat_map(|row| [&row.call, &row.put]).flatten()
}

async fn snapshot(
    rt: &Runtime,
    chain: &OptionChain,
    spot_key: &str,
    width: usize,
    seen: &mut Seen,
) -> Result<Value> {
    let (quotes, spot, atm, shown) = loop {
        let asked = strikes_to_quote(seen.atm, width, chain.rows.len());
        let mut keys = vec![spot_key.to_string()];
        keys.extend(legs(&chain.rows[asked.clone()]).map(key));
        let refs: Vec<_> = keys.iter().map(String::as_str).collect();
        let quotes = rt.with_session(|api| api.quote(&refs).raw()).await?;
        // Kite allows one quote request a second.
        let next_quote = tokio::time::Instant::now() + Duration::from_secs(1);
        let spot = quotes[spot_key]["last_price"]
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
        seen.atm = Some(atm);
        let shown = around(atm, width, chain.rows.len());
        if asked.start <= shown.start && shown.end <= asked.end {
            break (quotes, spot, atm, shown);
        }
        tokio::time::sleep_until(next_quote).await;
    };
    let window = &chain.rows[shown.clone()];
    ensure!(
        legs(window).any(|leg| quotes[key(leg)].is_object()),
        "no option quotes available"
    );
    let mut leg = |l: &OptionLeg| {
        let symbol = key(l);
        let q = &quotes[&symbol];
        let oi = q["oi"].as_f64().filter(|v| v.is_finite() && *v >= 0.0);
        let delta = oi.and_then(|v| {
            let previous = seen.oi.insert(l.instrument_token, v);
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
                "atm": i + shown.start == atm,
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

#[cfg(test)]
mod tests {
    use super::{MAX_QUOTES, strikes_to_quote};

    #[test]
    fn the_first_request_quotes_all_it_can_and_later_ones_only_the_window() {
        assert_eq!(strikes_to_quote(None, 10, 190), 0..190);
        let long = strikes_to_quote(None, 10, 268);
        assert_eq!(long, 9..258);
        assert!(long.len() * 2 < MAX_QUOTES);

        assert_eq!(strikes_to_quote(Some(100), 10, 190), 85..116);
        assert_eq!(strikes_to_quote(Some(3), 10, 190), 0..19);
        assert_eq!(strikes_to_quote(Some(189), 25, 190), 159..190);
    }
}
