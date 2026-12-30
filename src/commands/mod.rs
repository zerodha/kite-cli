mod alert_orders;
mod alerts;
mod auth;
mod config_cmd;
mod gtt;
mod historical;
mod margins;
mod market;
mod mf;
mod options;
mod orders;
mod portfolio;
mod request;
mod stream;
pub(crate) mod upgrade;
mod user;
mod watchlist;

use crate::app::errors::{OutcomeUnknown, write_outcome_unknown};
use crate::app::output::Output;
use crate::app::runtime::Runtime;
use crate::cli::{Cli, Commands, ConfirmArgs, LegacyQuotesCommands, StreamMode, TuiArgs};
use crate::instruments::{self, Instrument, InstrumentStore};
use anyhow::{Context, Result};
use kiteconnect::{Call, KiteConnect};
use std::io::{self, IsTerminal};

/// # Errors
/// Returns an error if command validation, configuration, or execution fails.
pub async fn run(cli: Cli) -> Result<Output> {
    let rt = Runtime::from_cli(&cli);

    let Some(command) = cli.command else {
        if rt.json || !io::stdin().is_terminal() {
            eprintln!("no command given; run `kite --help` or run interactively for setup");
            std::process::exit(2);
        }
        crate::tui::run(
            &rt,
            TuiArgs {
                mode: StreamMode::Quote,
                token: vec![],
                tokens: vec![],
            },
        )
        .await?;
        return Ok(Output::None);
    };

    match command {
        Commands::Options { command } => options::handle(&rt, command).await,
        Commands::Completions { shell } => {
            use clap::CommandFactory;
            use std::io::Write;
            let mut script = Vec::new();
            clap_complete::generate(shell, &mut Cli::command(), "kite", &mut script);
            if rt.json {
                return Ok(Output::Json(
                    serde_json::json!({"script": String::from_utf8(script)?}),
                ));
            }
            io::stdout().lock().write_all(&script)?;
            Ok(Output::None)
        }
        Commands::Doctor { no_live } => config_cmd::doctor(&rt, no_live).await,
        Commands::Upgrade(args) => upgrade::upgrade(&rt, &args).await,
        Commands::Config { command } => config_cmd::handle(&rt, &command),
        Commands::Auth { command } => auth::handle(&rt, command).await,
        Commands::User { command } => user::handle(&rt, command).await,
        Commands::Orders { command } => orders::handle(&rt, command).await,
        Commands::Portfolio { command } => portfolio::handle(&rt, command).await,
        Commands::Market { command } => market::handle(&rt, command).await,
        Commands::Quotes { command } => match command {
            LegacyQuotesCommands::Ltp(args) => {
                market::quote(&rt, market::QuoteKind::Ltp, args).await
            }
            LegacyQuotesCommands::Ohlc(args) => {
                market::quote(&rt, market::QuoteKind::Ohlc, args).await
            }
            LegacyQuotesCommands::Full(args) => {
                market::quote(&rt, market::QuoteKind::Full, args).await
            }
        },
        Commands::Historical { command } => historical::handle(&rt, command).await,
        Commands::Margins { command } => margins::handle(&rt, command).await,
        Commands::Gtt { command } => gtt::handle(&rt, command).await,
        Commands::Alerts { command } => alerts::handle(&rt, command).await,
        Commands::Mf { command } => mf::handle(&rt, command).await,
        Commands::Stream { command } => stream::handle(&rt, command).await,
        Commands::Watchlist { command } => watchlist::handle(&rt, command).await,
        Commands::Tui(args) => stream::tui(&rt, args).await,
        Commands::Request { command } => request::handle(&rt, command).await,
    }
}

async fn send_unless_dry_run<T>(
    rt: &Runtime,
    confirm: &ConfirmArgs,
    build: impl Fn(KiteConnect) -> Call<T>,
    action: &str,
    headline: impl Into<String>,
) -> Result<Output> {
    let headline = headline.into();
    let call = build(KiteConnect::builder("dry-run").build()?);
    let request =
        crate::util::dry_run_request(call.request(), &format!("add --confirm to {action}"));
    let summary = crate::app::render::order_summary(&request["body"]["form"]);
    let form = request["body"]["form"].clone();
    let value = if confirm.is_dry_run() {
        request
    } else {
        rt.with_session(|api| build(api).raw())
            .await
            .map_err(|error| write_error(error, "check the account state with `kite orders list`, `kite gtt list`, `kite alerts list`, `kite watchlist list`, or `kite portfolio positions` before retrying"))?
    };
    Ok(Output::view(value, move |value, doc| {
        crate::app::render::write_result(value, &headline, &summary, doc);
        if form.get("old_product").is_some() && value["dry_run"] != true {
            crate::app::render::generic(&form, doc);
        }
    }))
}

/// Splits `EXCHANGE:SYMBOL`.
fn split_instrument(requested: &str) -> Result<(&str, &str)> {
    requested
        .split_once(':')
        .map(|(exchange, symbol)| (exchange.trim(), symbol.trim()))
        .filter(|(exchange, symbol)| !exchange.is_empty() && !symbol.is_empty())
        .with_context(|| format!("expected EXCHANGE:SYMBOL, got `{requested}`"))
}

fn find_instrument<'a>(store: &'a InstrumentStore, requested: &str) -> Result<&'a Instrument> {
    let (exchange, symbol) = split_instrument(requested)?;
    store
        .by_exact_symbol(symbol)
        .into_iter()
        // Kite's alerts and watchlists name an index `INDICES:NIFTY 50`.
        .find(|instrument| {
            instrument.exchange.eq_ignore_ascii_case(exchange)
                || instrument.is_index() && exchange.eq_ignore_ascii_case("INDICES")
        })
        .with_context(|| format!("instrument not found: {requested}"))
}

/// The instrument list, or the last one saved when today's cannot be downloaded.
/// Orders must not be made from this: an old list can have old lot and tick sizes.
async fn instrument_list(rt: &Runtime) -> Result<InstrumentStore> {
    let error = match instruments::load(&rt.app_uuid()?).await {
        Ok(store) => return Ok(store),
        Err(error) => error,
    };
    let Some((store, saved)) = instruments::load_recent().await else {
        return Err(anyhow::Error::msg(error));
    };
    eprintln!(
        "warning: today's instrument list did not load ({error}); using the one saved on {} IST",
        crate::tui::format::datetime_ist_string(saved)
    );
    Ok(store)
}

pub(super) fn write_error(error: anyhow::Error, check: &'static str) -> anyhow::Error {
    if error
        .downcast_ref::<kiteconnect::Error>()
        .is_some_and(write_outcome_unknown)
    {
        error.context(OutcomeUnknown { check })
    } else {
        error
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[tokio::test]
    async fn every_dry_run_write_ignores_invalid_config() {
        let dir = std::env::temp_dir().join(format!("kite-command-dry-run-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("config.json");
        std::fs::write(&path, "{invalid json").unwrap();
        for (args, method, endpoint) in [
            (
                "orders place --exchange NSE --tradingsymbol INFY --transaction-type BUY --order-type MARKET --quantity 1 --product CNC --market-protection -1",
                "POST",
                "/orders/regular",
            ),
            (
                "orders modify --order-id 123 --quantity 2",
                "PUT",
                "/orders/regular/123",
            ),
            (
                "orders cancel --order-id 123",
                "DELETE",
                "/orders/regular/123",
            ),
            (
                "portfolio convert --exchange NSE --tradingsymbol INFY --transaction-type BUY --position-type day --quantity 1 --old-product MIS --new-product CNC",
                "PUT",
                "/portfolio/positions",
            ),
            (
                r#"gtt place --condition-json {"trigger_values":[100]} --orders-json [{}]"#,
                "POST",
                "/gtt/triggers",
            ),
            (
                r#"gtt modify --trigger-id 123 --type single --condition-json {"trigger_values":[100]} --orders-json [{}]"#,
                "PUT",
                "/gtt/triggers/123",
            ),
            ("gtt delete --trigger-id 123", "DELETE", "/gtt/triggers/123"),
            ("alerts delete alert-uuid", "DELETE", "/alerts"),
            ("request post /audit --form safe=value", "POST", "/audit"),
            ("request put /audit --body-json {}", "PUT", "/audit"),
            ("request delete /audit", "DELETE", "/audit"),
        ] {
            for flags in [vec![], vec!["--dry-run"], vec!["--confirm", "--dry-run"]] {
                let cli = Cli::parse_from(
                    ["kite", "--json", "--config", path.to_str().unwrap()]
                        .into_iter()
                        .chain(args.split_whitespace())
                        .chain(flags),
                );
                let Output::View(value, _) = run(cli).await.unwrap() else {
                    panic!("expected JSON");
                };
                assert_eq!(value["dry_run"], true);
                assert_eq!(value["method"], method);
                assert_eq!(value["path"], endpoint);
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
