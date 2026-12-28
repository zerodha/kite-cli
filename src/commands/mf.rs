use crate::app::errors::error_in_body;
use crate::app::output::Output;
use crate::app::render;
use crate::app::runtime::Runtime;
use crate::cli::{MfCommands, MfInstrumentDumpArgs};
use crate::util::{csv_records, search_csv};
use anyhow::{Context, Result};
use kiteconnect::{KiteConnect, RawResponse};
use serde_json::json;
use std::fs;

const INSTRUMENT_COLUMNS: &[&str] = &[
    "tradingsymbol",
    "name",
    "minimum_purchase_amount",
    "minimum_redemption_quantity",
    "last_price",
];

pub async fn handle(rt: &Runtime, command: MfCommands) -> Result<Output> {
    let holdings = matches!(&command, MfCommands::Holdings);
    let columns: &[&str] = match &command {
        MfCommands::Holdings => &[
            "fund",
            "folio",
            "quantity",
            "average_price",
            "last_price",
            "pnl",
        ],
        MfCommands::Sips => &[
            "sip_id",
            "fund",
            "status",
            "instalment_amount",
            "frequency",
            "next_instalment",
            "completed_instalments",
        ],
        MfCommands::Orders | MfCommands::Order { .. } => &[
            "order_id",
            "fund",
            "transaction_type",
            "status",
            "quantity",
            "amount",
            "average_price",
            "last_price",
            "status_message",
        ],
        MfCommands::Instruments(_) | MfCommands::Search(_) => INSTRUMENT_COLUMNS,
    };
    let value = match command {
        MfCommands::Orders => rt.with_session(|api| api.mf_orders().raw()).await?,
        MfCommands::Order { order_id } => {
            rt.with_session(|api| api.mf_order_info(&order_id).raw())
                .await?
        }
        MfCommands::Sips => rt.with_session(|api| api.mf_sips().raw()).await?,
        MfCommands::Holdings => rt.with_session(|api| api.mf_holdings().raw()).await?,
        MfCommands::Instruments(args) => return instruments(rt, args).await,
        MfCommands::Search(args) => {
            let response = mf_instruments_csv(rt).await?;
            let csv = String::from_utf8_lossy(response.body());
            let matches = search_csv(&csv, &args.query, args.limit)?;
            json!({ "query": args.query, "matches": matches })
        }
    };
    Ok(Output::view(value, move |value, doc| {
        if holdings {
            let mut value = value.clone();
            if let Some(rows) = value.as_array_mut() {
                for row in rows {
                    if let Some(row) = row.as_object_mut() {
                        let pnl = row
                            .get("quantity")
                            .and_then(serde_json::Value::as_f64)
                            .zip(row.get("last_price").and_then(serde_json::Value::as_f64))
                            .zip(row.get("average_price").and_then(serde_json::Value::as_f64))
                            .map(|((quantity, last_price), average_price)| {
                                quantity * (last_price - average_price)
                            });
                        row.insert("pnl".into(), json!(pnl));
                    }
                }
            }
            render::mf_records(&value, columns, doc);
        } else {
            render::mf_records(value, columns, doc);
        }
    }))
}

async fn mf_instruments_csv(rt: &Runtime) -> Result<RawResponse> {
    let client = KiteConnect::builder("unused")
        .user_agent(crate::app::http::user_agent())
        .header("X-Kite-App-UUID", rt.app_uuid()?)
        .build()?;
    csv_response(&client).await
}

async fn csv_response(client: &KiteConnect) -> Result<RawResponse> {
    let response = client.mf_instruments().response().await?;
    if let Some(error) = serde_json::from_slice(response.body())
        .ok()
        .and_then(|body| error_in_body(&body, response.status()))
    {
        return Err(kiteconnect::Error::from(error).into());
    }
    Ok(response)
}

async fn instruments(rt: &Runtime, args: MfInstrumentDumpArgs) -> Result<Output> {
    let response = mf_instruments_csv(rt).await?;
    let csv = String::from_utf8_lossy(response.body());
    if let Some(out) = args.out {
        fs::write(&out, response.body())
            .with_context(|| format!("failed to write {}", out.display()))?;
        return Ok(Output::view(
            json!({
                "path": out,
                "endpoint": "/mf/instruments",
                "bytes": response.body().len(),
                "format": "csv",
            }),
            render::generic,
        ));
    }

    let (records, truncated) = csv_records(&csv, args.limit)?;
    Ok(Output::view(
        json!({ "endpoint": "/mf/instruments", "format": "csv", "limit": args.limit, "truncated": truncated, "records": records }),
        |value, doc| render::mf_records(value, INSTRUMENT_COLUMNS, doc),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use httpmock::prelude::*;

    #[tokio::test]
    async fn an_error_with_http_200_is_not_a_fund_list() {
        for (body, message) in [
            (
                r#"{"status":"error","message":"Try again.","error_type":"GeneralException"}"#,
                Some("kite API error GeneralException (HTTP 200): Try again."),
            ),
            ("tradingsymbol,name\nMOCK,Mock Fund\n", None),
        ] {
            let server = MockServer::start_async().await;
            server
                .mock_async(|when, then| {
                    when.method(GET).path("/mf/instruments");
                    then.status(200).body(body);
                })
                .await;
            let client = KiteConnect::builder("test-key")
                .base_url(server.base_url())
                .build()
                .unwrap();
            let result = csv_response(&client).await;
            assert_eq!(
                result.err().map(|error| error.to_string()).as_deref(),
                message
            );
        }
    }

    #[test]
    fn instrument_tables_render_csv_with_mf_precision() {
        let csv = concat!(
            "tradingsymbol,name,minimum_purchase_amount,minimum_redemption_quantity,last_price\n",
            "MOCK,Mock Fund,500,0.001,2081.4984\n",
            "MOCK2,Mock Fund,500,4999.75,13\n",
            "MOCK3,Mock Fund,500,6777,13\n",
            "MOCK4,Mock Fund,500,-123456.75,13\n",
            "MOCK5,Mock Fund,500,-0.0004,13\n",
            "MOCK6,Mock Fund,500,-0.0006,13\n",
            "MOCK7,Mock Fund,500,0.9996,13\n",
        );
        let (records, _) = csv_records(csv, 0).unwrap();
        let matches = search_csv(csv, "Mock", 0).unwrap();

        for value in [json!({"records": records}), json!({"matches": matches})] {
            let mut doc = render::Doc::default();
            render::mf_records(&value, INSTRUMENT_COLUMNS, &mut doc);
            let mut out = Vec::new();
            doc.write(
                &mut out,
                render::Term::default(),
                &mut Vec::new(),
                render::Term::default(),
            )
            .unwrap();
            let text = String::from_utf8(out).unwrap();
            let rows: Vec<_> = text
                .lines()
                .skip(1)
                .map(|row| row.split_whitespace().collect::<Vec<_>>())
                .collect();
            assert_eq!(
                rows,
                [
                    ["MOCK", "Mock", "Fund", "500.00", "0.001", "2,081.498"],
                    ["MOCK2", "Mock", "Fund", "500.00", "4,999.75", "13.000"],
                    ["MOCK3", "Mock", "Fund", "500.00", "6,777", "13.000"],
                    ["MOCK4", "Mock", "Fund", "500.00", "-1,23,456.75", "13.000"],
                    ["MOCK5", "Mock", "Fund", "500.00", "0", "13.000"],
                    ["MOCK6", "Mock", "Fund", "500.00", "-0.001", "13.000"],
                    ["MOCK7", "Mock", "Fund", "500.00", "1", "13.000"],
                ]
            );
        }
    }
}
