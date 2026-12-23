use crate::app::output::Output;
use crate::app::render::{Col, Doc, Table};
use crate::app::runtime::Runtime;
use crate::cli::WatchlistCommands;
use anyhow::{Context, Result, bail};
use kiteconnect::Request;
use serde_json::Value;

/// Version header the Kite web app sends for marketwatch endpoints.
const MARKETWATCH_VERSION: &str = "3.2.0";

/// Base path for the marketwatch API the TUI uses.
const MARKETWATCH_PATH: &str = "/api/marketwatch";

pub async fn handle(rt: &Runtime, command: WatchlistCommands) -> Result<Output> {
    match command {
        WatchlistCommands::List => list(rt).await,
        WatchlistCommands::Show { name } => show(rt, &name).await,
        WatchlistCommands::Create { name } => create(rt, &name).await,
        WatchlistCommands::Rename { old, new } => rename(rt, &old, &new).await,
        WatchlistCommands::Delete { name } => delete(rt, &name).await,
        WatchlistCommands::Add {
            watchlist,
            instrument,
        } => add(rt, &watchlist, &instrument).await,
        WatchlistCommands::Remove {
            watchlist,
            instrument,
        } => remove(rt, &watchlist, &instrument).await,
    }
}

/// `kite watchlist list` — every watchlist on the account, grouped by section.
async fn list(rt: &Runtime) -> Result<Output> {
    let catalog = catalog(rt).await?;
    Ok(Output::view(catalog, |value, doc| {
        render_catalog(value, doc);
    }))
}

/// `kite watchlist show <name>` — instruments inside one watchlist.
async fn show(rt: &Runtime, name: &str) -> Result<Output> {
    let watch = resolve_watchlist(rt, name)
        .await?
        .with_context(|| format!("watchlist not found: {name}"))?;
    let detail = detail(rt, watch.id.as_str()).await?;
    let title = watch.title();
    Ok(Output::view(detail, move |value, doc| {
        render_detail(value, &title, doc);
    }))
}

/// `kite watchlist create <name>` — new watchlist appended after the existing sections.
async fn create(rt: &Runtime, name: &str) -> Result<Output> {
    let name = check_name(name)?;
    let catalog = catalog(rt).await?;
    let weight = catalog.as_array().map_or(0, Vec::len);
    let request = Request::post(MARKETWATCH_PATH)
        .kite_version(MARKETWATCH_VERSION)
        .form(vec![("name", name.clone()), ("weight", weight.to_string())]);
    let value = rt.with_session(|api| api.call(request).raw()).await?;
    let id = value
        .get("id")
        .map(crate::app::render::scalar)
        .unwrap_or_default();
    let headline = format!("watchlist created: {name}");
    Ok(Output::view(
        serde_json::json!({ "id": id.clone(), "name": name }),
        move |_, doc| {
            doc.success(&headline);
            if !id.is_empty() {
                doc.line(vec![format!("  id: {id}").into()]);
            }
        },
    ))
}

/// `kite watchlist rename <old> <new>` — rename by name or id.
async fn rename(rt: &Runtime, old: &str, new: &str) -> Result<Output> {
    let new = check_name(new)?;
    let watch = resolve_watchlist(rt, old)
        .await?
        .context(format!("watchlist not found: {old}"))?;
    if watch.name.as_deref().is_some_and(|name| name == new) {
        bail!("watchlist is already named {new}");
    }
    let request = Request::put(format!("{MARKETWATCH_PATH}/{}", watch.id))
        .kite_version(MARKETWATCH_VERSION)
        .form(vec![("name", new.clone())]);
    rt.with_session(|api| api.call(request).raw()).await?;
    let label = watch.title();
    let headline = format!("watchlist renamed: {label} -> {new}");
    Ok(Output::view(
        serde_json::json!({ "id": watch.id, "name": new }),
        move |_, doc| {
            doc.success(&headline);
        },
    ))
}

/// `kite watchlist delete <name>` — delete a watchlist and its instruments.
async fn delete(rt: &Runtime, name: &str) -> Result<Output> {
    let watch = resolve_watchlist(rt, name)
        .await?
        .context(format!("watchlist not found: {name}"))?;
    let label = watch.title();
    let request = Request::delete(format!("{MARKETWATCH_PATH}/{}", watch.id))
        .kite_version(MARKETWATCH_VERSION);
    rt.with_session(|api| api.call(request).raw()).await?;
    let headline = format!("watchlist deleted: {label}");
    Ok(Output::view(
        serde_json::json!({ "id": watch.id }),
        move |_, doc| {
            doc.success(&headline);
        },
    ))
}

/// `kite watchlist add <watchlist> <instrument>` — append an instrument.
async fn add(rt: &Runtime, watchlist: &str, instrument: &str) -> Result<Output> {
    let watch = resolve_watchlist(rt, watchlist)
        .await?
        .context(format!("watchlist not found: {watchlist}"))?;
    let (exchange, symbol) = resolve_instrument(rt, instrument).await?;
    let label = format!("{exchange}:{symbol}");
    let exchange_label = exchange.clone();
    let symbol_label = symbol.clone();
    // Append after the last item of the first group, mirroring the TUI.
    let detail = detail(rt, watch.id.as_str()).await?;
    let (group, weight) =
        append_target(&detail).context("this watchlist has no group to add to")?;
    let request = Request::post(format!("{MARKETWATCH_PATH}/{}/items", watch.id))
        .kite_version(MARKETWATCH_VERSION)
        .form(vec![
            ("exchange", exchange),
            ("tradingsymbol", symbol),
            ("weight", weight.to_string()),
            ("group", group),
        ]);
    rt.with_session(|api| api.call(request).raw()).await?;
    let title = watch.title();
    let headline = format!("added {label} to {title}");
    Ok(Output::view(
        serde_json::json!({
            "id": watch.id,
            "exchange": exchange_label,
            "tradingsymbol": symbol_label,
        }),
        move |_, doc| {
            doc.success(&headline);
        },
    ))
}

/// `kite watchlist remove <watchlist> <instrument>` — remove an instrument.
async fn remove(rt: &Runtime, watchlist: &str, instrument: &str) -> Result<Output> {
    let watch = resolve_watchlist(rt, watchlist)
        .await?
        .context(format!("watchlist not found: {watchlist}"))?;
    let (exchange, symbol) = resolve_instrument(rt, instrument).await?;
    let label = format!("{exchange}:{symbol}");
    let symbol_label = symbol.clone();
    let detail = detail(rt, watch.id.as_str()).await?;
    let item_id = find_item(&detail, &exchange, &symbol)
        .with_context(|| format!("{label} is not on this watchlist"))?;
    let request = Request::delete(format!("{MARKETWATCH_PATH}/{}/items/{}", watch.id, item_id))
        .kite_version(MARKETWATCH_VERSION);
    rt.with_session(|api| api.call(request).raw()).await?;
    let title = watch.title();
    let headline = format!("removed {label} from {title}");
    Ok(Output::view(
        serde_json::json!({ "id": watch.id, "tradingsymbol": symbol_label }),
        move |_, doc| {
            doc.success(&headline);
        },
    ))
}

/// One catalog entry: a watchlist id with its display name.
#[derive(Clone)]
struct WatchRef {
    id: String,
    name: Option<String>,
}

impl WatchRef {
    /// Display name, falling back to the id when the server sends none.
    fn title(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.id.clone())
    }
}

/// Fetch the catalog and find one watchlist by name (case-insensitive) or id.
///
/// # Errors
/// Returns an error when the catalog request fails or several lists share the name.
async fn resolve_watchlist(rt: &Runtime, query: &str) -> Result<Option<WatchRef>> {
    let catalog = catalog(rt).await?;
    let entries = catalog_entries(&catalog);
    let mut named = entries.iter().filter(|entry| {
        entry
            .name
            .as_deref()
            .is_some_and(|name| name.eq_ignore_ascii_case(query))
    });
    if let Some(first) = named.next() {
        let count = 1 + named.count();
        if count == 1 {
            return Ok(Some(first.clone()));
        }
        bail!("{count} watchlists are named {query}, switch by id");
    }
    Ok(entries.iter().find(|entry| entry.id == query).cloned())
}

/// Flatten the catalog sections into a list of watchlist references.
fn catalog_entries(catalog: &Value) -> Vec<WatchRef> {
    catalog
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|section| section["items"].as_array().into_iter().flatten())
        .map(|item| WatchRef {
            id: item["id"].as_str().unwrap_or_default().to_string(),
            name: item["name"].as_str().map(str::to_string),
        })
        .filter(|entry| !entry.id.is_empty())
        .collect()
}

/// GET /api/marketwatch — the catalog envelope's `data`.
///
/// # Errors
/// Returns an error when the request fails or the payload is malformed.
async fn catalog(rt: &Runtime) -> Result<Value> {
    let request = Request::get(MARKETWATCH_PATH).kite_version(MARKETWATCH_VERSION);
    let value = rt.with_session(|api| api.call(request).raw()).await?;
    if !value.is_array() {
        bail!("bad marketwatch list payload: expected an array of sections");
    }
    Ok(value)
}

/// GET /api/marketwatch/{id}/items — one watchlist's groups and items.
///
/// # Errors
/// Returns an error when the request fails or the payload is malformed.
async fn detail(rt: &Runtime, id: &str) -> Result<Value> {
    let request =
        Request::get(format!("{MARKETWATCH_PATH}/{id}/items")).kite_version(MARKETWATCH_VERSION);
    let value = rt.with_session(|api| api.call(request).raw()).await?;
    if !value.is_object() {
        bail!("bad marketwatch items payload: expected an object");
    }
    Ok(value)
}

/// Resolve EXCHANGE:SYMBOL into canonical instrument fields, case-insensitively.
///
/// Mirrors the TUI's instrument matching: exact symbol, exchange compared
/// ignoring case. Indices map to the INDICES exchange like the alerts flow.
///
/// # Errors
/// Returns an error when the form is wrong or the master has no match.
async fn resolve_instrument(rt: &Runtime, requested: &str) -> Result<(String, String)> {
    let (exchange, symbol) = requested
        .split_once(':')
        .filter(|(exchange, symbol)| !exchange.trim().is_empty() && !symbol.trim().is_empty())
        .with_context(|| format!("expected EXCHANGE:SYMBOL, got `{requested}`"))?;
    let store = crate::instruments::load(&rt.app_uuid()?)
        .await
        .map_err(anyhow::Error::msg)?;
    let instrument = store
        .by_exact_symbol(symbol)
        .into_iter()
        .find(|instrument| instrument.exchange.eq_ignore_ascii_case(exchange.trim()))
        .with_context(|| format!("instrument not found: {requested}"))?;
    let exchange = if instrument.is_index() {
        "INDICES"
    } else {
        &instrument.exchange
    };
    Ok((exchange.to_string(), instrument.tradingsymbol.clone()))
}

/// The first group and the weight one past its last item, mirroring the TUI.
fn append_target(detail: &Value) -> Option<(String, f64)> {
    let group = detail["groups"].as_array()?.first()?;
    let group_id = group["id"].as_str()?;
    let last = group["items"].as_array()?.last();
    let base = last
        .and_then(|item| item["weight"].as_f64())
        .unwrap_or_else(|| group["weight"].as_f64().unwrap_or(0.0));
    Some((group_id.to_string(), base + 0.0001))
}

/// Find a watchlist item id by exchange and symbol, ignoring case and whitespace.
fn find_item(detail: &Value, exchange: &str, symbol: &str) -> Option<String> {
    let symbol = compact_upper(symbol);
    detail["groups"].as_array()?.iter().find_map(|group| {
        group["items"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|item| {
                item["tradingsymbol"]
                    .as_str()
                    .is_some_and(|stored| compact_upper(stored) == symbol)
                    && (exchange.is_empty()
                        || item["exchange"]
                            .as_str()
                            .is_some_and(|stored| stored.eq_ignore_ascii_case(exchange)))
            })
            .and_then(|item| item["id"].as_str())
            .map(str::to_string)
    })
}

/// Compact for case-insensitive, whitespace-free comparison.
fn compact_upper(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_uppercase)
        .collect()
}

/// Reject empty or oversized watchlist names.
fn check_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        bail!("watchlist name must contain 1 to 100 characters");
    }
    Ok(name.to_string())
}

/// Render the catalog as one table, grouped by section with dim headers.
fn render_catalog(value: &Value, doc: &mut Doc) {
    let sections = value.as_array().filter(|sections| !sections.is_empty());
    let Some(sections) = sections else {
        doc.empty("No watchlists.");
        return;
    };
    let mut rows = 0;
    for section in sections {
        let items: &[Value] = section["items"].as_array().map_or(&[], Vec::as_slice);
        if items.is_empty() {
            continue;
        }
        doc.title(
            section["name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .unwrap_or("Watchlists"),
        );
        let mut table = Table::new(vec![
            Col::text("NAME"),
            Col::text("ID"),
            Col::text("EDITABLE"),
        ]);
        for item in items {
            rows += 1;
            table.row(vec![
                item["name"].as_str().unwrap_or("–").into(),
                item["id"].as_str().unwrap_or("–").into(),
                if item["is_static"].as_bool().unwrap_or(false) {
                    "curated".into()
                } else {
                    "yes".into()
                },
            ]);
        }
        doc.table(table).blank();
    }
    if rows == 0 {
        doc.empty("No watchlists.");
    }
}

/// Render one watchlist's items, grouped with dim headers and a count total.
fn render_detail(value: &Value, title: &str, doc: &mut Doc) {
    doc.title(title);
    let groups: &[Value] = value["groups"].as_array().map_or(&[], Vec::as_slice);
    let mut table = Table::new(vec![
        Col::text("INSTRUMENT"),
        Col::text("SEGMENT"),
        Col::number("TOKEN"),
    ]);
    let mut rows = 0;
    for group in groups {
        let items: &[Value] = group["items"].as_array().map_or(&[], Vec::as_slice);
        if items.is_empty() {
            continue;
        }
        let name = group["name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .unwrap_or("Group");
        table.dim_row(vec![format!("— {name} —").into(), "".into(), "".into()]);
        for item in items {
            rows += 1;
            let exchange = item["exchange"].as_str().unwrap_or_default();
            let symbol = item["tradingsymbol"].as_str().unwrap_or_default();
            table.row(vec![
                crate::tui::format::instrument_label(exchange, symbol).into(),
                item["segment"].as_str().unwrap_or("–").into(),
                item["instrument_token"]
                    .as_u64()
                    .map_or_else(|| "–".into(), |token| token.to_string())
                    .into(),
            ]);
        }
    }
    if rows == 0 {
        doc.empty("This watchlist is empty.");
        return;
    }
    table.total(vec![format!("Total: {rows}").into(), "".into(), "".into()]);
    doc.table(table);
}
