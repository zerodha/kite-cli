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

use crate::app::output::Output;
use crate::app::runtime::Runtime;
use crate::cli::{Cli, Commands, ConfirmArgs, LegacyQuotesCommands, StreamMode, TuiArgs};
use crate::instruments::{Instrument, InstrumentStore};
use anyhow::{Context, Result, bail};
use kiteconnect::{Call, KiteConnect};
use std::io::{self, IsTerminal};

/// # Errors
/// Returns an error if command validation, configuration, or execution fails.
pub async fn run(cli: Cli) -> Result<Output> {
    let rt = Runtime::from_cli(&cli);
    // In text output the banner sits above every table; JSON output carries a
    // "demo" field, so a machine reading stdout still hears it on stderr.
    if rt.is_demo() && rt.json {
        eprintln!(
            "DEMO MODE: every value comes from sample data in this binary; no Kite account is used and no order can be sent."
        );
    }

    let Some(command) = cli.command else {
        if rt.is_demo() {
            bail!("{NO_TUI_IN_DEMO}");
        }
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

    let output = match command {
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
        Commands::Tui(args) => {
            if rt.is_demo() {
                bail!("{NO_TUI_IN_DEMO}");
            }
            stream::tui(&rt, args).await
        }
        Commands::Request { command } => request::handle(&rt, command).await,
    }?;
    Ok(if rt.is_demo() {
        demo_output(output)
    } else {
        output
    })
}

const NO_TUI_IN_DEMO: &str = "demo mode has no live ticker, so the terminal UI is unavailable; run a command such as `kite --demo portfolio holdings`";

/// Marks demo output so no reader can mistake it for live data: a `demo` field
/// on an object payload, and a banner line above every table.
fn demo_output(output: Output) -> Output {
    const BANNER: &str = "DEMO DATA - sample values from this binary, not live market data";
    fn mark(value: &mut serde_json::Value) {
        if let serde_json::Value::Object(map) = value {
            map.insert("demo".into(), serde_json::Value::Bool(true));
        }
    }
    match output {
        Output::Json(mut value) => {
            mark(&mut value);
            Output::Json(value)
        }
        Output::View(mut value, renderer) => {
            mark(&mut value);
            Output::View(
                value,
                Box::new(move |value, doc| {
                    doc.warn(BANNER);
                    renderer(value, doc);
                }),
            )
        }
        Output::Check {
            passed,
            mut value,
            renderer,
        } => {
            mark(&mut value);
            Output::Check {
                passed,
                value,
                renderer: Box::new(move |value, doc| {
                    doc.warn(BANNER);
                    renderer(value, doc);
                }),
            }
        }
        other => other,
    }
}

async fn send_unless_dry_run<T>(
    rt: &Runtime,
    confirm: &ConfirmArgs,
    build: impl Fn(KiteConnect) -> Call<T>,
    action: &str,
    headline: impl Into<String>,
) -> Result<Output> {
    if rt.is_demo() && !confirm.is_dry_run() {
        bail!("demo mode is read-only; nothing was sent. Drop --confirm to see the request.");
    }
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
        .find(|instrument| instrument.exchange.eq_ignore_ascii_case(exchange))
        .with_context(|| format!("instrument not found: {requested}"))
}

pub(super) fn write_error(error: anyhow::Error, check: &str) -> anyhow::Error {
    if matches!(
        error.downcast_ref::<kiteconnect::Error>(),
        Some(kiteconnect::Error::Transport(_))
    ) {
        error.context(format!("the write outcome is unknown; {check}"))
    } else {
        error
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    /// Demo mode must never look like a live write, even with --confirm.
    #[tokio::test]
    async fn demo_mode_refuses_a_confirmed_write() {
        let _env = crate::app::runtime::TestEnv::clear().await;
        let cli = Cli::parse_from([
            "kite",
            "--demo",
            "orders",
            "place",
            "--exchange",
            "NSE",
            "--tradingsymbol",
            "INFY",
            "--transaction-type",
            "BUY",
            "--order-type",
            "MARKET",
            "--quantity",
            "1",
            "--product",
            "CNC",
            "--market-protection",
            "-1",
            "--confirm",
        ]);
        let Err(error) = run(cli).await else {
            panic!("demo mode accepted a confirmed write");
        };
        assert!(
            error.to_string().contains("demo mode is read-only"),
            "{error}"
        );
    }

    /// Demo mode has no session, so an auth command is refused instead of
    /// clearing the real saved access token.
    #[tokio::test]
    async fn demo_mode_refuses_auth_commands() {
        let _env = crate::app::runtime::TestEnv::clear().await;
        for args in [
            vec!["kite", "--demo", "auth", "logout"],
            vec!["kite", "--demo", "auth", "login", "AB1234"],
        ] {
            let Err(error) = run(Cli::parse_from(args)).await else {
                panic!("demo mode ran an auth command");
            };
            assert!(
                error.to_string().contains("demo mode has no Kite session"),
                "{error}"
            );
        }
    }

    /// The terminal UI needs a live ticker, which demo mode does not have.
    #[tokio::test]
    async fn demo_mode_refuses_the_terminal_ui() {
        let _env = crate::app::runtime::TestEnv::clear().await;
        let Err(error) = run(Cli::parse_from(["kite", "--demo", "tui"])).await else {
            panic!("demo mode opened the terminal UI");
        };
        assert!(error.to_string().contains("no live ticker"), "{error}");
    }

    /// Demo output is labelled in JSON, not only in tables.
    #[tokio::test]
    async fn demo_mode_marks_json_output() {
        let _env = crate::app::runtime::TestEnv::clear().await;
        let Output::View(value, _) = run(Cli::parse_from([
            "kite", "--demo", "--json", "user", "profile",
        ]))
        .await
        .unwrap() else {
            panic!("expected a view");
        };
        assert_eq!(value["demo"], true);
        assert_eq!(value["user_id"], "DEMO");
    }

    /// Demo mode answers from the server it starts, so it needs no config file
    /// and must not create one.
    #[tokio::test]
    async fn demo_mode_reads_no_config() {
        let _env = crate::app::runtime::TestEnv::clear().await;
        let path = std::env::temp_dir().join("kite-demo-absent/config.json");
        assert!(!path.exists(), "the test config path must not exist");
        let Output::View(value, _) = run(Cli::parse_from([
            "kite",
            "--demo",
            "--json",
            "--config",
            path.to_str().unwrap(),
            "portfolio",
            "holdings",
        ]))
        .await
        .unwrap() else {
            panic!("expected a view");
        };
        assert_eq!(value.as_array().unwrap().len(), 2);
        assert_eq!(value[0]["tradingsymbol"], "INFY");
        assert!(!path.exists(), "demo mode wrote a config file");
    }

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
                "gtt place --condition-json {} --orders-json []",
                "POST",
                "/gtt/triggers",
            ),
            (
                "gtt modify --trigger-id 123 --type single --condition-json {} --orders-json []",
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
