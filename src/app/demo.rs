//! A demo Kite API served from this process, so the CLI can be explored
//! without a Kite account. Every value it answers with is fixed sample data:
//! it never reaches Kite, writes are refused, and the terminal UI is not
//! available in demo mode because it has no live ticker to read.

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;

/// Starts the demo server on a loopback port and returns its root URL. The
/// serving thread runs for the rest of the process.
///
/// # Errors
/// Returns an error if the loopback listener cannot be bound.
pub fn start() -> std::io::Result<String> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    thread::Builder::new()
        .name("kite-demo".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                thread::spawn(move || serve(stream));
            }
        })?;
    Ok(format!("http://127.0.0.1:{port}"))
}

fn serve(mut stream: TcpStream) {
    let mut reader = BufReader::new(stream.try_clone().expect("clone loopback stream"));
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_string();
    let target = parts.next().unwrap_or("/").to_string();
    // Drain the headers so the client sees a complete request.
    for line in reader.lines().map_while(Result::ok) {
        if line.is_empty() {
            break;
        }
    }
    let path = target.split('?').next().unwrap_or("/");
    let query = target.split_once('?').map_or("", |(_, query)| query);
    let (status, content_type, body) = respond(&method, path, query);
    let response = format!(
        "HTTP/1.1 {status} {}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        if status == 200 { "OK" } else { "Not Found" },
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn respond(method: &str, path: &str, query: &str) -> (u16, &'static str, String) {
    if matches!(path, "/quote" | "/quote/ltp" | "/quote/ohlc") {
        return (
            200,
            "application/json",
            format!("{{\"status\":\"success\",\"data\":{}}}", quotes(query)),
        );
    }
    if path == "/instruments.json" {
        return (200, "application/json", instruments());
    }
    if path == "/mf/instruments" {
        return (200, "text/csv", MF_INSTRUMENTS.to_string());
    }
    let data = match path {
        "/user/profile" => {
            r#"{"user_id":"DEMO","user_name":"Demo Trader","user_shortname":"demo","user_type":"individual","meta":{"demat_consent":"consent"},"email":"demo@example.invalid","broker":"ZERODHA","exchanges":["NSE","BSE","NFO","BFO","MCX"],"products":["CNC","MIS","NRML","MTF"],"order_types":["MARKET","LIMIT","SL","SL-M"],"avatar_url":null}"#
        }
        "/user/margins" => MARGINS,
        "/portfolio/holdings" => HOLDINGS,
        "/portfolio/positions" => POSITIONS,
        "/orders" => ORDERS,
        "/trades" => TRADES,
        "/gtt/triggers" => GTT_TRIGGERS,
        "/alerts" => ALERTS,
        "/mf/holdings" => MF_HOLDINGS,
        "/mf/orders" => MF_ORDERS,
        "/mf/sips" => MF_SIPS,
        _ => return not_found(method, path),
    };
    (
        200,
        "application/json",
        format!("{{\"status\":\"success\",\"data\":{data}}}"),
    )
}

/// A quote for every `i=` instrument in the query, keyed by its name.
fn quotes(query: &str) -> String {
    let mut data = String::from("{");
    let mut first = true;
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        if key != "i" {
            continue;
        }
        let symbol = decode(value);
        if !first {
            data.push(',');
        }
        first = false;
        let (token, price) = match symbol.as_str() {
            "NSE:INFY" => (408_065, 1512.4),
            "NSE:RELIANCE" => (738_561, 2_604.75),
            "NSE:TCS" => (2_953_217, 4_120.3),
            "NSE:NIFTY 50" => (256_265, 24_150.2),
            "NFO:NIFTY26DECFUT" => (15_104_258, 24_265.5),
            _ => (0, 1000.0),
        };
        let _ = write!(
            data,
            "\"{symbol}\":{{\"instrument_token\":{token},\"last_price\":{price},\"net_change\":{net},\"ohlc\":{{\"open\":{open},\"high\":{high},\"low\":{low},\"close\":{close}}},\"volume\":1254300,\"average_price\":{price},\"last_quantity\":10,\"last_trade_time\":\"2026-12-25 15:20:00\",\"buy_quantity\":12400,\"sell_quantity\":11800,\"lower_circuit_limit\":{lower},\"upper_circuit_limit\":{upper},\"oi\":0,\"oi_day_high\":0,\"oi_day_low\":0,\"timestamp\":\"2026-12-25 15:20:00\",\"depth\":{{\"buy\":[{{\"price\":{bid},\"quantity\":120,\"orders\":3}}],\"sell\":[{{\"price\":{ask},\"quantity\":90,\"orders\":2}}]}}}}",
            net = price * 0.003,
            open = price * 0.99,
            high = price * 1.01,
            low = price * 0.98,
            close = price * 0.997,
            lower = price * 0.9,
            upper = price * 1.1,
            bid = price * 0.9999,
            ask = price * 1.0001
        );
    }
    data.push('}');
    data
}

/// Decodes the percent escapes a quote query carries.
fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                out.push(byte);
                index += 3;
                continue;
            }
        }
        out.push(if bytes[index] == b'+' {
            b' '
        } else {
            bytes[index]
        });
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn not_found(method: &str, path: &str) -> (u16, &'static str, String) {
    if matches!(method, "POST" | "PUT" | "DELETE") {
        // The demo server never pretends a write happened.
        return (
            405,
            "application/json",
            "{\"status\":\"error\",\"message\":\"demo mode is read-only: nothing was sent to Kite\",\"error_type\":\"DemoReadOnly\"}".to_string(),
        );
    }
    (
        404,
        "application/json",
        format!(
            "{{\"status\":\"error\",\"message\":\"demo mode has no {path}\",\"error_type\":\"DemoRoute\"}}"
        ),
    )
}

fn instruments() -> String {
    let rows = [
        (
            "INFY",
            "INFOSYS",
            408_065_u64,
            "EQ",
            "NSE",
            "1512.40",
            "0.10",
            1_u64,
            "",
        ),
        (
            "RELIANCE",
            "RELIANCE INDUSTRIES",
            738_561,
            "EQ",
            "NSE",
            "2604.75",
            "0.05",
            1,
            "",
        ),
        (
            "TCS",
            "TATA CONSULTANCY SERVICES",
            2_953_217,
            "EQ",
            "NSE",
            "4120.30",
            "0.05",
            1,
            "",
        ),
        (
            "NIFTY 50", "NIFTY 50", 256_265, "EQ", "INDICES", "24150.20", "0.05", 1, "",
        ),
        (
            "NIFTY26DECFUT",
            "NIFTY",
            15_104_258,
            "FUT",
            "NFO-FUT",
            "24265.50",
            "0.05",
            50,
            "2026-12-31",
        ),
    ];
    let mut json = String::from("[");
    for (index, (symbol, name, token, kind, segment, price, tick, lot, expiry)) in
        rows.iter().enumerate()
    {
        if index > 0 {
            json.push(',');
        }
        let _ = write!(
            json,
            "{{\"instrument_token\":{token},\"exchange_token\":{token},\"tradingsymbol\":\"{symbol}\",\"name\":\"{name}\",\"last_price\":{price},\"expiry\":\"{expiry}\",\"strike\":0.0,\"tick_size\":{tick},\"lot_size\":{lot},\"instrument_type\":\"{kind}\",\"segment\":\"{segment}\",\"exchange\":\"{}\"}}",
            if *segment == "NSE" || *segment == "INDICES" {
                "NSE"
            } else {
                "NFO"
            }
        );
    }
    json.push(']');
    json
}

/// Orders in the shape `kiteconnect::Order` decodes.
const ORDERS: &str = r#"[
{"account_id":null,"placed_by":"DEMO","order_id":"DEMO1001","exchange_order_id":"DEMOEX1","parent_order_id":null,"status":"COMPLETE","status_message":null,"status_message_raw":null,"order_timestamp":"2026-12-25 10:02:11","exchange_update_timestamp":null,"exchange_timestamp":"2026-12-25 10:02:11","variety":"regular","modified":false,"meta":null,"exchange":"NSE","tradingsymbol":"INFY","instrument_token":408065,"order_type":"LIMIT","transaction_type":"BUY","validity":"DAY","validity_ttl":null,"product":"CNC","quantity":5,"disclosed_quantity":0,"price":1505.0,"trigger_price":0.0,"average_price":1504.6,"filled_quantity":5,"pending_quantity":0,"cancelled_quantity":0,"auction_number":null,"market_protection":null,"tag":"demo","tags":[],"guid":null},
{"account_id":null,"placed_by":"DEMO","order_id":"DEMO1002","exchange_order_id":null,"parent_order_id":null,"status":"OPEN","status_message":"demo order, never sent","status_message_raw":null,"order_timestamp":"2026-12-25 11:40:02","exchange_update_timestamp":null,"exchange_timestamp":null,"variety":"regular","modified":false,"meta":null,"exchange":"NSE","tradingsymbol":"RELIANCE","instrument_token":738561,"order_type":"MARKET","transaction_type":"SELL","validity":"DAY","validity_ttl":null,"product":"MIS","quantity":10,"disclosed_quantity":0,"price":0.0,"trigger_price":0.0,"average_price":0.0,"filled_quantity":0,"pending_quantity":10,"cancelled_quantity":0,"auction_number":null,"market_protection":null,"tag":"demo","tags":[],"guid":null}
]"#;

/// Trades in the shape `kiteconnect::Trade` decodes.
const TRADES: &str = r#"[
{"trade_id":"DEMOT1","order_id":"DEMO1001","exchange_order_id":"DEMOEX1","exchange":"NSE","tradingsymbol":"INFY","instrument_token":408065,"transaction_type":"BUY","product":"CNC","quantity":5,"average_price":1504.6,"fill_timestamp":"2026-12-25 10:02:12","exchange_timestamp":"2026-12-25 10:02:11"}
]"#;

/// GTTs in the shape `kiteconnect::Gtt` decodes.
const GTT_TRIGGERS: &str = r#"[
{"id":9001,"user_id":"DEMO","parent_trigger":null,"type":"single","created_at":"2026-12-20 09:30:00","updated_at":"2026-12-20 09:30:00","expires_at":null,"status":"active","condition":{"exchange":"NSE","tradingsymbol":"INFY","last_price":1512.4,"trigger_values":[1400.0],"instrument_token":408065,"trailing_points":[]},"orders":[{"exchange":"NSE","tradingsymbol":"INFY","product":"CNC","order_type":"LIMIT","transaction_type":"BUY","quantity":5.0,"price":1401.0,"result":null}],"meta":null}
]"#;

/// Alerts in the shape `kiteconnect::Alert` decodes.
const ALERTS: &str = r#"[
{"type":"simple","user_id":"DEMO","uuid":"demo-alert-1","name":"INFY above 1550","status":"enabled","disabled_reason":null,"lhs_attribute":"LastTradedPrice","lhs_exchange":"NSE","lhs_tradingsymbol":"INFY","operator":">=","rhs_type":"constant","rhs_attribute":null,"rhs_exchange":null,"rhs_tradingsymbol":null,"rhs_constant":1550.0,"alert_count":0,"created_at":"2026-12-22 15:00:00","updated_at":"2026-12-22 15:00:00","basket":null}
]"#;

/// Mutual fund orders in the shape `kiteconnect::MfOrder` decodes.
const MF_ORDERS: &str = r#"[
{"order_id":"DEMOMF1","exchange_order_id":null,"tradingsymbol":"DEMOFLEX","status":"COMPLETE","status_message":null,"folio":"DEMO-FOLIO","fund":"Demo Flexi Cap Fund - Direct Plan - Growth","order_timestamp":"2026-12-18 12:00:00","exchange_timestamp":null,"settlement_id":null,"transaction_type":"BUY","variety":"regular","purchase_type":"fresh","quantity":100.25,"amount":4200.0,"last_price":46.8,"average_price":41.9,"placed_by":"DEMO","tag":"demo"}
]"#;

/// Mutual fund holdings in the shape `kiteconnect::MfHolding` decodes.
const MF_HOLDINGS: &str = r#"[
{"folio":"DEMO-FOLIO","fund":"Demo Flexi Cap Fund - Direct Plan - Growth","tradingsymbol":"DEMOFLEX","average_price":42.15,"last_price":46.8,"last_price_date":"2026-12-24","pnl":5582.33,"quantity":1200.5,"close_price":46.7,"day_change":0.1,"day_change_percentage":0.21}
]"#;

/// Positions in the shape `kiteconnect::Position` decodes.
const POSITIONS: &str = r#"{"net":[
{"tradingsymbol":"NIFTY26DECFUT","exchange":"NFO","instrument_token":15104258,"product":"NRML","quantity":50,"overnight_quantity":50,"multiplier":1.0,"average_price":24180.0,"close_price":24180.0,"last_price":24265.5,"value":1213275.0,"pnl":4275.0,"m2m":4275.0,"unrealised":4275.0,"realised":0.0,"buy_quantity":50,"buy_price":24180.0,"buy_value":1209000.0,"buy_m2m":0.0,"sell_quantity":0,"sell_price":0.0,"sell_value":0.0,"sell_m2m":0.0,"day_buy_quantity":0,"day_buy_price":0.0,"day_buy_value":0.0,"day_sell_quantity":0,"day_sell_price":0.0,"day_sell_value":0.0}
],"day":[
{"tradingsymbol":"INFY","exchange":"NSE","instrument_token":408065,"product":"MIS","quantity":0,"overnight_quantity":0,"multiplier":1.0,"average_price":0.0,"close_price":1508.1,"last_price":1512.4,"value":0.0,"pnl":186.0,"m2m":186.0,"unrealised":0.0,"realised":186.0,"buy_quantity":50,"buy_price":1508.4,"buy_value":75420.0,"buy_m2m":0.0,"sell_quantity":50,"sell_price":1512.12,"sell_value":75606.0,"sell_m2m":0.0,"day_buy_quantity":50,"day_buy_price":1508.4,"day_buy_value":75420.0,"day_sell_quantity":50,"day_sell_price":1512.12,"day_sell_value":75606.0}
]}"#;

/// SIPs in the shape `kiteconnect::MfSip` decodes, following the field set of
/// the `mock_responses/mf_sips.json` fixture.
const MF_SIPS: &str = r#"[
{"sip_id":"DEMOSIP1","tradingsymbol":"DEMOFLEX","fund":"Demo Flexi Cap Fund - Direct Plan - Growth","dividend_type":"growth","transaction_type":"BUY","status":"ACTIVE","sip_type":"sip","created":"2026-08-05 10:00:00","frequency":"monthly","instalment_amount":5000.0,"instalments":-1,"last_instalment":"2026-12-05 08:30:00","pending_instalments":-1,"instalment_day":5,"completed_instalments":4,"next_instalment":"2027-01-05","trigger_price":0.0,"step_up":{},"sip_reg_num":null,"tag":"demo"},
{"sip_id":"DEMOSIP2","tradingsymbol":"DEMOINDEX","fund":"Demo Index Fund - Direct Plan - Growth","dividend_type":"growth","transaction_type":"BUY","status":"PAUSED","sip_type":"amc_sip","created":"2026-06-12 09:15:00","frequency":"quarterly","instalment_amount":2500.0,"instalments":8,"last_instalment":"2026-12-12 09:20:00","pending_instalments":5,"instalment_day":12,"completed_instalments":3,"next_instalment":"2027-03-12","trigger_price":0.0,"step_up":{"12-06":10},"sip_reg_num":"16055666","tag":"demo"}
]"#;

/// Segment margins in the shape `kiteconnect::Margins` decodes.
const MARGINS: &str = r#"{"equity":{"enabled":true,"net":250000.0,"available":{"adhoc_margin":0.0,"cash":150000.0,"collateral":100000.0,"intraday_payin":0.0,"live_balance":250000.0,"opening_balance":250000.0},"utilised":{"debits":0.0,"exposure":0.0,"m2m_realised":0.0,"m2m_unrealised":0.0,"option_premium":0.0,"payout":0.0,"span":0.0,"holding_sales":0.0,"turnover":0.0,"liquid_collateral":0.0,"stock_collateral":0.0,"delivery":0.0}},"commodity":null}"#;

/// Holdings in the shape `kiteconnect::Holding` decodes: every field it needs
/// is present, so the CLI can show quantity, value and P&L.
const HOLDINGS: &str = r#"[
{"tradingsymbol":"INFY","exchange":"NSE","instrument_token":408065,"isin":"INE009A01021","product":"CNC","price":1512.4,"used_quantity":0,"quantity":25,"t1_quantity":0,"realised_quantity":0,"authorised_quantity":0,"opening_quantity":25,"collateral_quantity":0,"collateral_type":"","discrepancy":false,"average_price":1420.5,"last_price":1512.4,"close_price":1508.1,"pnl":2297.5,"day_change":4.3,"day_change_percentage":0.29,"mtf":null},
{"tradingsymbol":"RELIANCE","exchange":"NSE","instrument_token":738561,"isin":"INE002A01018","product":"CNC","price":2604.75,"used_quantity":0,"quantity":10,"t1_quantity":0,"realised_quantity":0,"authorised_quantity":0,"opening_quantity":10,"collateral_quantity":0,"collateral_type":"","discrepancy":false,"average_price":2680.0,"last_price":2604.75,"close_price":2611.0,"pnl":-752.5,"day_change":-6.25,"day_change_percentage":-0.24,"mtf":null}
]"#;

const MF_INSTRUMENTS: &str = "tradingsymbol,fund,minimum_purchase_amount,minimum_redemption_quantity,last_price\nDEMOFLEX,Demo Flexi Cap Fund - Direct Plan - Growth,1000,0.001,46.8\nDEMOINDEX,Demo Index Fund - Direct Plan - Growth,500,0.001,128.45\n";

#[cfg(test)]
mod tests {
    use super::start;
    use crate::app::runtime::TestEnv;
    use std::collections::HashMap;

    fn demo_client(root: &str) -> kiteconnect::KiteConnect {
        let mut client = kiteconnect::KiteConnect::builder("demo")
            .base_url(root)
            .build()
            .unwrap();
        client.set_access_token(kiteconnect::AccessToken::new("demo-token").unwrap());
        client
    }

    /// Every route the CLI reads, decoded by the real client: a payload only
    /// counts if `kiteconnect` itself accepts it.
    #[tokio::test]
    async fn every_route_the_cli_reads_decodes_with_the_real_client() {
        let _env = TestEnv::clear().await;
        let root = start().unwrap();
        let client = demo_client(&root);

        let profile = client.profile().await.unwrap();
        assert_eq!(profile.user_id, "DEMO");
        let margins = client.margins().await.unwrap();
        assert!(margins.equity.enabled);
        assert!((margins.equity.net - 250_000.0).abs() < f64::EPSILON);

        let holdings = client.holdings().await.unwrap();
        assert_eq!(holdings.len(), 2);
        assert_eq!(holdings[0].tradingsymbol, "INFY");
        assert_eq!(holdings[0].quantity, 25);
        assert!((holdings[0].average_price - 1420.5).abs() < f64::EPSILON);

        let positions = client.positions().await.unwrap();
        assert_eq!(positions.net.len(), 1);
        assert_eq!(positions.day.len(), 1);

        let orders = client.orders().await.unwrap();
        assert_eq!(orders.len(), 2);
        assert_eq!(orders[0].status, "COMPLETE");
        let trades = client.trades().await.unwrap();
        assert_eq!(trades.len(), 1);
        let gtts = client.gtts().await.unwrap();
        assert_eq!(gtts.len(), 1);
        let alerts = client.alerts(&HashMap::new()).await.unwrap();
        assert_eq!(alerts.len(), 1);

        assert_eq!(client.mf_holdings().await.unwrap().len(), 1);
        assert_eq!(client.mf_orders().await.unwrap().len(), 1);
        let sips = client.mf_sips().await.unwrap();
        assert_eq!(sips.len(), 2);
        assert_eq!(sips[0].sip_id, "DEMOSIP1");
        assert_eq!(sips[1].status, "PAUSED");

        let ltp = client.ltp(&["NSE:INFY", "NSE:TCS"]).await.unwrap();
        assert!((ltp["NSE:INFY"].last_price - 1512.4).abs() < f64::EPSILON);
        assert_eq!(ltp["NSE:TCS"].instrument_token, 2_953_217);
        let quote = client.quote(&["NSE:INFY"]).await.unwrap();
        assert_eq!(quote["NSE:INFY"].instrument_token, 408_065);
        assert_eq!(quote["NSE:INFY"].depth.as_ref().unwrap().buy.len(), 1);
        let ohlc = client.ohlc(&["NSE:RELIANCE"]).await.unwrap();
        assert!((ohlc["NSE:RELIANCE"].ohlc.close - 2_596.94).abs() < 0.01);
    }

    /// The instrument master and the mutual fund master come from the demo
    /// server too, and the master parses into the store the CLI searches.
    #[tokio::test]
    async fn both_masters_load_from_the_demo_server() {
        let _env = TestEnv::clear().await;
        let root = start().unwrap();
        let store = crate::instruments::load(Some(&root), "00000000-0000-0000-0000-000000000000")
            .await
            .unwrap();
        assert_eq!(store.len(), 5);
        assert_eq!(store.by_exact_symbol("INFY")[0].instrument_token, 408_065);

        let response = demo_client(&root)
            .mf_instruments()
            .response()
            .await
            .unwrap();
        let csv = String::from_utf8_lossy(response.body());
        assert!(csv.contains("DEMOFLEX"), "{csv}");
    }

    /// A demo write never answers success.
    #[tokio::test]
    async fn a_write_is_refused_as_read_only() {
        let _env = TestEnv::clear().await;
        let root = start().unwrap();
        let client = demo_client(&root);
        let error = client
            .call(kiteconnect::Request::post("/orders/regular"))
            .await
            .unwrap_err();
        assert!(format!("{error}").contains("DemoReadOnly"), "{error}");
    }

    /// A symbol the demo does not know still answers, so the CLI never stalls
    /// on a decode error mid-flow.
    #[tokio::test]
    async fn an_unknown_symbol_gets_a_sample_quote() {
        let _env = TestEnv::clear().await;
        let root = start().unwrap();
        let ltp = demo_client(&root).ltp(&["NSE:UNKNOWN"]).await.unwrap();
        assert!((ltp["NSE:UNKNOWN"].last_price - 1000.0).abs() < f64::EPSILON);
    }
}
