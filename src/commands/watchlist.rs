use super::{find_instrument, send_unless_dry_run, split_instrument};
use crate::app::output::Output;
use crate::app::render::{Col, Doc, Table};
use crate::app::runtime::Runtime;
use crate::cli::{ConfirmArgs, WatchlistCommands};
use crate::watchlists::{Catalog, Detail, Item, Mutation, Summary};
use anyhow::{Context, Error, Result, bail};
use kiteconnect::Request;
use serde_json::Value;

pub async fn handle(rt: &Runtime, command: WatchlistCommands) -> Result<Output> {
    match command {
        WatchlistCommands::List => {
            let catalog = read(rt, Catalog::request()).await?;
            Ok(Output::view(catalog, render_catalog))
        }
        WatchlistCommands::Show { watchlist } => {
            let (_, summary) = find(rt, &watchlist).await?;
            let detail = read(rt, Detail::request(&summary.id).map_err(Error::msg)?).await?;
            let title = summary.title().to_string();
            Ok(Output::view(detail, move |value, doc| {
                render_detail(value, &title, doc);
            }))
        }
        WatchlistCommands::Create { name, confirm } => create(rt, &name, &confirm).await,
        WatchlistCommands::Rename {
            watchlist,
            name,
            confirm,
        } => rename(rt, &watchlist, &name, &confirm).await,
        WatchlistCommands::Delete { watchlist, confirm } => {
            let (_, summary) = find(rt, &watchlist).await?;
            summary.editable().map_err(Error::msg)?;
            let done = format!("Watchlist {} deleted", summary.title());
            let mutation = Mutation::Delete {
                name: summary.title().to_string(),
                watch: summary.id,
            };
            send(rt, &confirm, &mutation, "delete the watchlist", done).await
        }
        WatchlistCommands::Add {
            watchlist,
            instrument,
            confirm,
        } => add(rt, &watchlist, &instrument, &confirm).await,
        WatchlistCommands::Remove {
            watchlist,
            instrument,
            confirm,
        } => remove(rt, &watchlist, &instrument, &confirm).await,
    }
}

async fn create(rt: &Runtime, name: &str, confirm: &ConfirmArgs) -> Result<Output> {
    let name = checked_name(name)?;
    let catalog = catalog(rt).await?;
    refuse_taken_name(&catalog, &name)?;
    let done = format!("Watchlist {name} created");
    let mutation = Mutation::Create {
        name,
        weight: catalog.sections.len(),
    };
    send(rt, confirm, &mutation, "create the watchlist", done).await
}

async fn rename(
    rt: &Runtime,
    watchlist: &str,
    name: &str,
    confirm: &ConfirmArgs,
) -> Result<Output> {
    let name = checked_name(name)?;
    let (catalog, summary) = find(rt, watchlist).await?;
    summary.editable().map_err(Error::msg)?;
    // A change of case alone keeps the name taken by this same list.
    if summary.name == name || !summary.name.eq_ignore_ascii_case(&name) {
        refuse_taken_name(&catalog, &name)?;
    }
    let done = format!("Watchlist {} renamed to {name}", summary.title());
    let mutation = Mutation::Rename {
        watch: summary.id,
        name,
    };
    send(rt, confirm, &mutation, "rename the watchlist", done).await
}

async fn add(
    rt: &Runtime,
    watchlist: &str,
    instrument: &str,
    confirm: &ConfirmArgs,
) -> Result<Output> {
    split_instrument(instrument)?;
    let (summary, detail) = editable(rt, watchlist).await?;
    let store = super::instrument_list(rt).await?;
    let instrument = find_instrument(&store, instrument)?;
    let label = instrument.label();
    if detail.find(instrument).is_some() {
        bail!("{label} is already on {}", summary.title());
    }
    let done = format!("{label} added to {}", summary.title());
    let mutation = detail
        .add(
            &summary.id,
            None,
            &instrument.exchange,
            &instrument.tradingsymbol,
            label,
        )
        .map_err(Error::msg)?;
    send(rt, confirm, &mutation, "add the instrument", done).await
}

/// Looks for the name on the watchlist first, as a contract that has expired has
/// left the instrument list. That list is for a row under another name of the
/// instrument: an index, or a row without an exchange.
async fn remove(
    rt: &Runtime,
    watchlist: &str,
    instrument: &str,
    confirm: &ConfirmArgs,
) -> Result<Output> {
    let (exchange, symbol) = split_instrument(instrument)?;
    let (summary, detail) = editable(rt, watchlist).await?;
    let mut item = detail.items().find(|item| item.is(exchange, symbol));
    if item.is_none() {
        let store = super::instrument_list(rt).await?;
        item = find_instrument(&store, instrument)
            .ok()
            .and_then(|instrument| detail.find(instrument));
    }
    let item = item.with_context(|| format!("{instrument} is not on {}", summary.title()))?;
    let label = label(item);
    let done = format!("{label} removed from {}", summary.title());
    let mutation = Mutation::Remove {
        watch: summary.id.clone(),
        item: item.id.clone(),
        label,
    };
    send(rt, confirm, &mutation, "remove the instrument", done).await
}

async fn send(
    rt: &Runtime,
    confirm: &ConfirmArgs,
    mutation: &Mutation,
    action: &str,
    done: String,
) -> Result<Output> {
    let request = mutation.request().map_err(Error::msg)?;
    send_unless_dry_run(rt, confirm, |api| api.call(request.clone()), action, done).await
}

async fn read(rt: &Runtime, request: Request) -> Result<Value> {
    rt.with_session(|api| api.call(request).raw()).await
}

async fn catalog(rt: &Runtime) -> Result<Catalog> {
    serde_json::from_value(read(rt, Catalog::request()).await?)
        .context("Kite sent a watchlist list this version cannot read")
}

async fn find(rt: &Runtime, watchlist: &str) -> Result<(Catalog, Summary)> {
    let catalog = catalog(rt).await?;
    let summary = catalog
        .find(watchlist)
        .map_err(Error::msg)?
        .with_context(|| format!("no watchlist is named {watchlist}; see `kite watchlist list`"))?
        .clone();
    Ok((catalog, summary))
}

async fn editable(rt: &Runtime, watchlist: &str) -> Result<(Summary, Detail)> {
    let (_, summary) = find(rt, watchlist).await?;
    summary.editable().map_err(Error::msg)?;
    let detail: Detail =
        serde_json::from_value(read(rt, Detail::request(&summary.id).map_err(Error::msg)?).await?)
            .context("Kite sent a watchlist this version cannot read")?;
    detail.editable().map_err(Error::msg)?;
    Ok((summary, detail))
}

fn checked_name(name: &str) -> Result<String> {
    match name.trim() {
        "" => bail!("a watchlist needs a name"),
        name => Ok(name.to_string()),
    }
}

/// Two lists with one name could only be told apart by ID.
fn refuse_taken_name(catalog: &Catalog, name: &str) -> Result<()> {
    if catalog
        .summaries()
        .any(|summary| summary.name.eq_ignore_ascii_case(name))
    {
        bail!("a watchlist is already named {name}");
    }
    Ok(())
}

fn label(item: &Item) -> String {
    crate::tui::format::instrument_label(&item.exchange, &item.tradingsymbol)
}

fn render_catalog(value: &Value, doc: &mut Doc) {
    let sections = value.as_array().into_iter().flatten();
    let mut table = Table::new(vec![
        Col::text("NAME"),
        Col::text("ID"),
        Col::text("SECTION"),
        Col::text("EDITABLE"),
    ]);
    let mut empty = true;
    for section in sections {
        for item in section["items"].as_array().into_iter().flatten() {
            empty = false;
            let curated = item["is_static"].as_bool().unwrap_or_default();
            table.row(vec![
                text(&item["name"]).into(),
                crate::app::render::scalar(&item["id"]).into(),
                text(&section["name"]).into(),
                if curated { "no" } else { "yes" }.into(),
            ]);
        }
    }
    if empty {
        doc.empty("No watchlists.");
    } else {
        doc.table(table);
    }
}

fn render_detail(value: &Value, title: &str, doc: &mut Doc) {
    doc.title(title);
    let mut table = Table::new(vec![
        Col::text("INSTRUMENT"),
        Col::text("GROUP"),
        Col::number("TOKEN"),
    ]);
    let mut empty = true;
    for group in value["groups"].as_array().into_iter().flatten() {
        for item in group["items"].as_array().into_iter().flatten() {
            empty = false;
            table.row(vec![
                crate::tui::format::instrument_label(
                    item["exchange"].as_str().unwrap_or_default(),
                    item["tradingsymbol"].as_str().unwrap_or_default(),
                )
                .into(),
                text(&group["name"]).into(),
                crate::app::render::scalar(&item["instrument_token"]).into(),
            ]);
        }
    }
    if empty {
        doc.empty("This watchlist is empty.");
    } else {
        doc.table(table);
    }
}

fn text(value: &Value) -> &str {
    value
        .as_str()
        .filter(|text| !text.is_empty())
        .unwrap_or("–")
}
