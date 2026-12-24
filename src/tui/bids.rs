use crate::tui::data::api_err;
use kiteconnect::KiteConnect;
use kiteconnect::Request;
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    Ipo,
    Government,
    Auctions,
    CorporateActions,
    Sse,
}

#[derive(Debug, Default)]
pub struct State {
    pub ipo: Option<Vec<Instrument>>,
    pub government: Option<Vec<Instrument>>,
    pub corporate_actions: Option<Vec<Instrument>>,
    pub sse: Option<Vec<Instrument>>,
    pub applications: Option<Vec<Application>>,
    pub auctions_error: Option<String>,
    pub ipo_error: Option<String>,
    pub government_error: Option<String>,
    pub corporate_actions_error: Option<String>,
    pub sse_error: Option<String>,
    pub applications_error: Option<String>,
}

impl State {
    pub fn instruments(&self, section: Section) -> Option<&[Instrument]> {
        match section {
            Section::Ipo => self.ipo.as_deref(),
            Section::Government => self.government.as_deref(),
            Section::Auctions => None,
            Section::CorporateActions => self.corporate_actions.as_deref(),
            Section::Sse => self.sse.as_deref(),
        }
    }

    pub fn error(&self, section: Section) -> Option<&str> {
        match section {
            Section::Ipo => self.ipo_error.as_deref(),
            Section::Government => self.government_error.as_deref(),
            Section::Auctions => None,
            Section::CorporateActions => self.corporate_actions_error.as_deref(),
            Section::Sse => self.sse_error.as_deref(),
        }
    }

    pub fn set_instruments(&mut self, section: Section, result: Result<Vec<Instrument>, String>) {
        let (data, error) = match result {
            Ok(data) => (Some(data), None),
            Err(error) => (None, Some(error)),
        };
        match section {
            Section::Ipo => (self.ipo, self.ipo_error) = (data, error),
            Section::Government => (self.government, self.government_error) = (data, error),
            Section::Auctions => {}
            Section::CorporateActions => {
                (self.corporate_actions, self.corporate_actions_error) = (data, error);
            }
            Section::Sse => (self.sse, self.sse_error) = (data, error),
        }
    }

    pub fn set_applications(&mut self, result: Result<Vec<Application>, String>) {
        match result {
            Ok(data) => {
                self.applications = Some(data);
                self.applications_error = None;
            }
            Err(error) => {
                self.applications = None;
                self.applications_error = Some(error);
            }
        }
    }
}

impl Section {
    pub const ALL: [Self; 5] = [
        Self::Ipo,
        Self::Government,
        Self::Auctions,
        Self::CorporateActions,
        Self::Sse,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Ipo => "IPO",
            Self::Government => "Govt. securities",
            Self::Auctions => "Auctions",
            Self::CorporateActions => "Corporate actions",
            Self::Sse => "SSE IPO",
        }
    }

    pub fn cycle(self, delta: isize) -> Self {
        let index = Self::ALL.iter().position(|item| *item == self).unwrap_or(0);
        let next = (index.cast_signed() + delta).rem_euclid(Self::ALL.len().cast_signed());
        Self::ALL[usize::try_from(next).expect("remainder is nonnegative")]
    }

    pub fn web_url(self) -> &'static str {
        match self {
            Self::Ipo => "https://kite.zerodha.com/bids/ipo",
            Self::Government => "https://kite.zerodha.com/bids/gsecs",
            Self::Auctions => "https://kite.zerodha.com/bids/auctions",
            Self::CorporateActions => "https://kite.zerodha.com/bids/corporate-actions",
            Self::Sse => "https://kite.zerodha.com/bids/sse",
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct InvestorType {
    #[serde(default, deserialize_with = "null_default")]
    pub min_price: f64,
    #[serde(default, deserialize_with = "null_default")]
    pub max_price: f64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct BidOrder {
    #[serde(default)]
    pub status: String,
    #[serde(default, deserialize_with = "null_default")]
    pub price: f64,
    #[serde(default, deserialize_with = "null_default")]
    pub quantity: i64,
}

impl BidOrder {
    pub fn is_live(&self) -> bool {
        !self.status.eq_ignore_ascii_case("failed")
            && !self.status.eq_ignore_ascii_case("cancelled")
    }
}

/// What Kite web shows in a bid row's last column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BidStatus {
    Action(&'static str),
    Live(String),
    Closed(String),
}

impl BidStatus {
    pub fn of(label: String, live: bool) -> Self {
        if live {
            Self::Live(label)
        } else {
            Self::Closed(label)
        }
    }
}

/// The status of an issue that has not opened. Kite has no such status for
/// bids, so it is set here.
const UPCOMING: &str = "upcoming";

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Instrument {
    #[serde(skip)]
    pub ipo_url: Option<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub symbol: String,
    #[serde(default, deserialize_with = "null_default")]
    pub tradingsymbol: String,
    #[serde(default, deserialize_with = "null_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_default")]
    pub kind: String,
    #[serde(default, deserialize_with = "null_default")]
    pub sub_type: String,
    #[serde(default, deserialize_with = "null_default")]
    pub status: String,
    #[serde(default, deserialize_with = "null_default")]
    pub start_at: String,
    #[serde(default, deserialize_with = "null_default")]
    pub end_at: String,
    #[serde(default, deserialize_with = "null_default")]
    pub series: String,
    #[serde(default, deserialize_with = "null_default")]
    pub min_price: f64,
    #[serde(default, deserialize_with = "null_default")]
    pub min_qty: i64,
    #[serde(default, deserialize_with = "null_default")]
    pub indicative_yield: f64,
    #[serde(default, deserialize_with = "null_default")]
    pub investor_types: Vec<InvestorType>,
    #[serde(default)]
    pub order: Option<BidOrder>,
    #[serde(default)]
    pub orders: Option<Vec<BidOrder>>,
}

impl Instrument {
    pub fn label(&self) -> &str {
        if !self.symbol.is_empty() {
            &self.symbol
        } else if !self.tradingsymbol.is_empty() {
            &self.tradingsymbol
        } else {
            &self.name
        }
    }

    pub fn gsec_status(&self) -> BidStatus {
        self.order
            .as_ref()
            .map_or(BidStatus::Action("Place bid"), |order| {
                BidStatus::of(order.status.to_ascii_uppercase(), order.is_live())
            })
    }

    pub fn corporate_action_status(&self) -> BidStatus {
        let orders = self.orders.as_deref().unwrap_or_default();
        let live = orders.iter().filter(|order| order.is_live()).count();
        let Some(current) = orders
            .iter()
            .find(|order| order.is_live())
            .or_else(|| orders.first())
        else {
            return BidStatus::Action("Place bid");
        };
        let status = current.status.to_ascii_uppercase();
        let label = if live > 1 && self.kind == "ofs" {
            format!("{status} ({live})")
        } else {
            status
        };
        BidStatus::of(label, current.is_live())
    }

    pub fn sse_status(&self) -> BidStatus {
        if !self.is_open() {
            return BidStatus::Closed(self.status.to_ascii_uppercase());
        }
        let applied = self
            .orders
            .as_deref()
            .is_some_and(|orders| orders.iter().any(BidOrder::is_live));
        if applied {
            BidStatus::Live("Applied".to_string())
        } else if self.status == "ongoing" {
            BidStatus::Action("Give back")
        } else {
            BidStatus::Action("Pre-apply")
        }
    }

    pub fn is_sme(&self) -> bool {
        self.sub_type.eq_ignore_ascii_case("sme") || self.kind == "sme"
    }

    pub fn is_open(&self) -> bool {
        matches!(self.status.as_str(), "ongoing" | "preapply")
    }

    pub fn is_upcoming(&self) -> bool {
        self.status == UPCOMING
    }

    pub fn price_band(&self) -> Option<(f64, f64)> {
        let category = self.investor_types.first()?;
        (category.max_price > 0.0).then_some((category.min_price, category.max_price))
    }

    pub fn min_amount(&self) -> Option<f64> {
        let (_, max_price) = self.price_band()?;
        #[expect(
            clippy::cast_precision_loss,
            reason = "display-only minimum bid amount uses f64"
        )]
        let amount = max_price * self.min_qty as f64;
        (self.min_qty > 0).then_some(amount)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Application {
    #[serde(default, deserialize_with = "null_default")]
    pub symbol: String,
    #[serde(default, deserialize_with = "null_default")]
    pub investor_type: String,
    #[serde(default, deserialize_with = "null_default")]
    pub created_at: String,
    #[serde(default, deserialize_with = "null_default")]
    pub status: String,
    #[serde(default, deserialize_with = "null_default")]
    pub allotment_quantity: i64,
}

impl Application {
    pub fn is_live(&self) -> bool {
        !self.status.eq_ignore_ascii_case("failed")
            && !self.status.eq_ignore_ascii_case("cancelled")
    }
}

fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Debug)]
pub enum Event {
    Instruments {
        section: Section,
        result: Result<Vec<Instrument>, String>,
    },
    Applications(Result<Vec<Application>, String>),
    /// The bids still loaded, but the widget with the upcoming IPOs did not.
    CalendarFailed(String),
}

pub async fn fetch_instruments(
    client: &KiteConnect,
    section: Section,
) -> Result<Vec<Instrument>, String> {
    let request = match section {
        Section::Ipo => {
            Request::get("/bids/ipo/instruments").query([("type", "sme"), ("type", "ipo")])
        }
        Section::Government => Request::get("/bids/gsecs/instruments"),
        Section::CorporateActions => Request::get("/bids/corp_actions/instruments"),
        Section::Sse => Request::get("/bids/ipo/instruments").query([("type", "sse")]),
        Section::Auctions => return Err("auction holdings use the auction endpoint".to_string()),
    };
    let value = client.call(request).raw().await.map_err(api_err)?;
    flatten_grouped(value)
}

/// The IPOs, and why the upcoming ones are missing when their widget fails.
async fn fetch_ipos(client: &KiteConnect) -> Result<(Vec<Instrument>, Option<String>), String> {
    let (bids, calendar) = tokio::join!(
        fetch_instruments(client, Section::Ipo),
        fetch_calendar(client)
    );
    let mut rows = bids?;
    let failure = match calendar {
        Ok(issues) => {
            merge_calendar(&mut rows, issues);
            None
        }
        Err(error) => Some(error),
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    prepare_ipos(&mut rows, &crate::tui::format::datetime_ist_string(now));
    Ok((rows, failure))
}

/// Marks the issues that have not opened yet and puts the list in reading
/// order: open first, then upcoming by opening date, with unannounced dates
/// last.
fn prepare_ipos(rows: &mut [Instrument], now_ist: &str) {
    // Kite sends local IST timestamps in YYYY-MM-DD HH:MM:SS order.
    for row in &mut *rows {
        if !row.is_open() && row.start_at.as_str() > now_ist {
            UPCOMING.clone_into(&mut row.status);
        }
    }
    rows.sort_by_cached_key(|row| match row.status.as_str() {
        "ongoing" => (0, None),
        "preapply" => (1, None),
        // The two sources write the time differently, so only the date counts.
        UPCOMING => {
            let date = row.start_at.get(..10).map(str::to_owned);
            (if date.is_some() { 2 } else { 3 }, date)
        }
        _ => (4, None),
    });
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CalendarIssue {
    #[serde(deserialize_with = "null_default")]
    url: String,
    #[serde(deserialize_with = "null_default")]
    tradingsymbol: String,
    #[serde(deserialize_with = "null_default")]
    name: String,
    #[serde(rename = "type", deserialize_with = "null_default")]
    kind: String,
    #[serde(deserialize_with = "null_default")]
    upcoming: bool,
    #[serde(deserialize_with = "null_default")]
    closed: bool,
    #[serde(deserialize_with = "null_default")]
    start_date: String,
    #[serde(deserialize_with = "null_default")]
    end_date: String,
    #[serde(deserialize_with = "null_default")]
    price_from: String,
    #[serde(deserialize_with = "null_default")]
    price_to: String,
}

impl CalendarIssue {
    fn details_url(&self) -> Option<String> {
        // The widget sometimes returns a double slash after /ipo/.
        let path = self
            .url
            .strip_prefix("https://zerodha.com/ipo/")?
            .trim_start_matches('/');
        let (id, slug) = path.trim_end_matches('/').split_once('/')?;
        if id.is_empty()
            || !id.bytes().all(|b| b.is_ascii_digit())
            || slug.is_empty()
            || !slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return None;
        }
        Some(format!("https://zerodha.com/ipo/{id}/{slug}"))
    }
}

async fn fetch_calendar(client: &KiteConnect) -> Result<Vec<CalendarIssue>, String> {
    let value = client
        .call(Request::get("/api/widgets/ipo"))
        .raw()
        .await
        .map_err(api_err)?;
    serde_json::from_value(value).map_err(|err| format!("bad IPO widget payload: {err}"))
}

fn merge_calendar(rows: &mut Vec<Instrument>, issues: Vec<CalendarIssue>) {
    for issue in issues {
        if !issue.upcoming || issue.closed || issue.tradingsymbol.is_empty() {
            continue;
        }
        let ipo_url = issue.details_url();
        if let Some(row) = rows
            .iter_mut()
            .find(|row| row.label().eq_ignore_ascii_case(&issue.tradingsymbol))
        {
            row.ipo_url = ipo_url;
            continue;
        }
        let low = issue.price_from.parse().unwrap_or_default();
        let high = issue.price_to.parse().unwrap_or(low);
        rows.push(Instrument {
            ipo_url,
            symbol: issue.tradingsymbol,
            name: issue.name,
            sub_type: issue.kind,
            status: UPCOMING.into(),
            start_at: issue.start_date,
            end_at: issue.end_date,
            investor_types: vec![InvestorType {
                min_price: low,
                max_price: high,
            }],
            ..Instrument::default()
        });
    }
}

pub async fn fetch_applications(client: &KiteConnect) -> Result<Vec<Application>, String> {
    let value = client
        .call(Request::get("/ipo/applications"))
        .raw()
        .await
        .map_err(api_err)?;
    serde_json::from_value(value).map_err(|err| format!("bad IPO applications payload: {err}"))
}

pub fn flatten_grouped(value: Value) -> Result<Vec<Instrument>, String> {
    #[derive(Deserialize)]
    struct Group {
        #[serde(default, rename = "type")]
        kind: String,
        #[serde(default, deserialize_with = "null_default")]
        items: Vec<Instrument>,
    }
    let groups: Vec<Group> =
        serde_json::from_value(value).map_err(|err| format!("bad grouped bids payload: {err}"))?;
    Ok(groups
        .into_iter()
        .flat_map(|group| {
            let kind = group.kind;
            group.items.into_iter().map(move |mut item| {
                item.kind.clone_from(&kind);
                item
            })
        })
        .collect())
}

pub fn spawn_refresh_instruments(
    client: KiteConnect,
    tx: mpsc::Sender<crate::tui::event::AppEvent>,
    section: Section,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let send = |event| crate::tui::data::send(&tx, crate::tui::data::DataEvent::Bids(event));
        let result = if section == Section::Ipo {
            match fetch_ipos(&client).await {
                Ok((rows, failure)) => {
                    if let Some(error) = failure {
                        send(Event::CalendarFailed(error)).await;
                    }
                    Ok(rows)
                }
                Err(error) => Err(error),
            }
        } else {
            fetch_instruments(&client, section).await
        };
        send(Event::Instruments { section, result }).await;
    })
}

pub fn spawn_refresh_applications(
    client: KiteConnect,
    tx: mpsc::Sender<crate::tui::event::AppEvent>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let result = fetch_applications(&client).await;
        crate::tui::data::send(
            &tx,
            crate::tui::data::DataEvent::Bids(Event::Applications(result)),
        )
        .await;
    })
}

#[cfg(test)]
mod tests {
    use super::{Section, fetch_applications, fetch_instruments, flatten_grouped};
    use crate::tui::data::fetch_auctions;
    use httpmock::prelude::*;
    use kiteconnect::KiteConnect;
    use serde_json::json;

    fn client(server: &MockServer) -> KiteConnect {
        KiteConnect::builder("test-key")
            .access_token(kiteconnect::AccessToken::new("test_token").unwrap())
            .base_url(server.base_url())
            .build()
            .expect("client")
    }

    fn response(data: &serde_json::Value) -> String {
        json!({"status": "success", "data": data}).to_string()
    }

    #[test]
    fn flatten_grouped_keeps_kind() {
        let rows = flatten_grouped(json!([
            {"type": "tbill", "items": [{"id": 1, "name": "T-Bill"}]},
            {"type": "sgb", "items": [{"id": 2, "tradingsymbol": "SGB"}]}
        ]))
        .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].kind, "tbill");
        assert_eq!(rows[1].label(), "SGB");
    }

    #[tokio::test]
    async fn authenticated_ipo_widget_supplements_bids() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/bids/ipo/instruments");
            then.status(200)
                .body(response(&json!([{"type":"ipo","items":[
                    {"symbol":"OLD","status":"closed"}, {"symbol":"NOW","status":"preapply"}
                ]}])));
        });
        server.mock(|when, then| {
            when.method(GET)
                .path("/api/widgets/ipo")
                .header("authorization", "token test-key:test_token");
            then.status(200).body(response(&json!([
                {"tradingsymbol":"NOW","upcoming":true},
                {"tradingsymbol":"PAST","closed":true,"upcoming":true},
                {"tradingsymbol":"LIVE","live":true},
                {"url":"https://zerodha.com/ipo//42/next-ltd","tradingsymbol":"NEXT","type":"SME",
                 "upcoming":true,"start_date":"2026-12-28T00:00:00+05:30",
                 "end_date":"2026-12-30T16:30:00+05:30","price_from":"63","price_to":""},
                {"tradingsymbol":"LATER","upcoming":true,"start_date":null,"end_date":null,
                 "url":"https://example.com/ipo/43/later"}
            ])));
        });
        let (rows, failure) = super::fetch_ipos(&client(&server)).await.unwrap();
        assert_eq!(failure, None);
        assert_eq!(
            rows.iter()
                .map(super::Instrument::label)
                .collect::<Vec<_>>(),
            ["NOW", "NEXT", "LATER", "OLD"]
        );
        assert!(rows[0].is_open());
        assert_eq!(
            rows[1].ipo_url.as_deref(),
            Some("https://zerodha.com/ipo/42/next-ltd")
        );
        assert!(rows[2].ipo_url.is_none());
        assert_eq!(rows[2].start_at, "");
        assert_eq!(
            crate::tui::format::date_span(&rows[1].start_at, &rows[1].end_at),
            "28–30 Dec"
        );
        assert!(rows[1].is_sme());
        assert_eq!(rows[1].price_band(), Some((63.0, 63.0)));
        assert_eq!(rows[1].min_qty, 0);
        assert_eq!(rows[1].min_amount(), None);
        assert_eq!(rows[2].price_band(), None);
    }

    #[test]
    fn upcoming_issues_are_in_opening_order_across_both_sources() {
        let issue = |symbol: &str, status: &str, start_at: &str| super::Instrument {
            symbol: symbol.into(),
            status: status.into(),
            start_at: start_at.into(),
            ..Default::default()
        };
        let mut rows = vec![
            issue("OLD", "closed", "2026-01-05 10:00:00"),
            issue("BID", "closed", "2026-12-30 10:00:00"),
            issue("TBA", "upcoming", ""),
            issue("SAMEDAY", "upcoming", "2026-12-30T00:00:00+05:30"),
            issue("FIRST", "upcoming", "2026-12-28T00:00:00+05:30"),
            issue("NOW", "ongoing", "2026-12-23 10:00:00"),
        ];
        super::prepare_ipos(&mut rows, "2026-12-24 12:00:00");
        let order: Vec<_> = rows.iter().map(super::Instrument::label).collect();
        assert_eq!(order, ["NOW", "FIRST", "BID", "SAMEDAY", "TBA", "OLD"]);
    }

    #[test]
    fn a_null_in_one_widget_issue_keeps_the_others() {
        let issues = serde_json::from_value(json!([
            {"tradingsymbol": "BARE", "upcoming": true, "closed": null, "url": null, "name": null,
             "type": null, "price_from": null, "price_to": null},
            {"tradingsymbol": null, "upcoming": null},
            {"tradingsymbol": "NEXT", "upcoming": true}
        ]))
        .unwrap();
        let mut rows = Vec::new();
        super::merge_calendar(&mut rows, issues);
        let symbols: Vec<_> = rows.iter().map(super::Instrument::label).collect();
        assert_eq!(symbols, ["BARE", "NEXT"]);
    }

    #[test]
    fn widget_preserves_bid_minimum_and_leaves_unknown_quantities_blank() {
        let mut rows = super::flatten_grouped(json!([{"type": "sme", "items": [
            {"symbol": "SMEIPO", "min_qty": 3200, "investor_types": [{"max_price": 81}]}
        ]}]))
        .unwrap();
        let calendar = serde_json::from_value(json!([
            {"tradingsymbol": "SMEIPO", "type": "SME", "upcoming": true},
            {"tradingsymbol": "MAIN", "type": "Mainboard", "upcoming": true,
             "price_from": "252", "price_to": "265"}
        ]))
        .unwrap();
        super::merge_calendar(&mut rows, calendar);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].min_qty, 3200);
        assert_eq!(rows[0].min_amount(), Some(259_200.0));
        assert_eq!(rows[1].min_qty, 0);
        assert_eq!(rows[1].min_amount(), None);
        assert_eq!(rows[1].price_band(), Some((252.0, 265.0)));
    }

    #[test]
    fn section_cycle_wraps() {
        assert_eq!(Section::Ipo.cycle(-1), Section::Sse);
        assert_eq!(Section::Sse.cycle(1), Section::Ipo);
        assert_eq!(
            Section::Government.web_url(),
            "https://kite.zerodha.com/bids/gsecs"
        );
    }

    #[tokio::test]
    async fn ipo_bids_stay_sorted_when_calendar_is_unavailable() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/bids/ipo/instruments")
                .query_param("type", "sme")
                .query_param("type", "ipo");
            then.status(200).body(response(&json!([
                {"type": "sme", "items": [
                    {"symbol": "OLD", "status": "closed", "start_at": "2020-01-01 10:00:00"},
                    {"symbol": "NEXT", "status": "closed", "start_at": "2099-01-01 10:00:00", "investor_types": null}
                ]},
                {"type": "ipo", "items": [
                    {"symbol": "EARLY", "status": "preapply", "start_at": "2099-01-01 10:00:00"},
                    {"symbol": "NOW", "status": "ongoing"}
                ]}
            ])));
        });
        let client = client(&server);
        let (ipos, failure) = super::fetch_ipos(&client).await.unwrap();
        assert!(failure.is_some());
        assert_eq!(
            ipos.iter()
                .map(super::Instrument::label)
                .collect::<Vec<_>>(),
            ["NOW", "EARLY", "NEXT", "OLD"]
        );
        assert!(ipos[2].is_sme());
        assert_eq!(ipos[2].status, "upcoming");
        assert!(!ipos[2].is_open());
    }

    #[tokio::test]
    async fn fetches_other_bid_sections_and_existing_applications() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/bids/gsecs/instruments");
            then.status(200).body(response(&json!([{
                "type": "gsec",
                "items": [{"id": "G1", "symbol": "GSEC", "min_price": null,
                    "max_price": null, "indicative_yield": null}]
            }])));
        });
        server.mock(|when, then| {
            when.method(GET).path("/bids/corp_actions/instruments");
            then.status(200).body(response(&json!([{
                "type": "buyback",
                "items": [{"id": "C1", "symbol": "CORP", "orders": null}]
            }])));
        });
        server.mock(|when, then| {
            when.method(GET)
                .path("/bids/ipo/instruments")
                .query_param("type", "sse");
            then.status(200).body(response(&json!([{
                "type": "sse",
                "items": [{"id": "S1", "symbol": "SSE", "investor_types": [
                    {"code": "IND", "min_investment_amount": null, "cutoff_price": null}
                ]}]
            }])));
        });
        server.mock(|when, then| {
            when.method(GET).path("/ipo/applications");
            then.status(200).body(response(&json!([{
                "id": "A1", "instrument_id": "OLD", "symbol": "OLDIPO",
                "status": "allotted", "allotment_quantity": null
            }])));
        });
        server.mock(|when, then| {
            when.method(GET).path("/portfolio/holdings/auctions");
            then.status(200).body(response(&json!([{
                "tradingsymbol": "AUCTION", "exchange": "NSE", "instrument_token": 1,
                "isin": "", "product": "CNC", "price": 0, "quantity": 2,
                "t1_quantity": 0, "realised_quantity": 0, "authorised_quantity": 0,
                "opening_quantity": 0, "collateral_quantity": 0, "collateral_type": "",
                "discrepancy": false, "average_price": 0, "last_price": 0,
                "close_price": 0, "pnl": 0, "day_change": 0, "day_change_percentage": 0,
                "auction_number": "7"
            }])));
        });

        let client = client(&server);
        assert_eq!(
            fetch_instruments(&client, Section::Government)
                .await
                .unwrap()[0]
                .label(),
            "GSEC"
        );
        assert_eq!(
            fetch_instruments(&client, Section::CorporateActions)
                .await
                .unwrap()[0]
                .kind,
            "buyback"
        );
        assert_eq!(
            fetch_instruments(&client, Section::Sse).await.unwrap()[0].label(),
            "SSE"
        );
        assert_eq!(
            fetch_applications(&client).await.unwrap()[0].symbol,
            "OLDIPO"
        );
        assert_eq!(
            fetch_auctions(&client).await.unwrap()[0].auction_number,
            "7"
        );
    }

    #[test]
    fn nullable_numeric_bid_fields_default_without_dropping_issue() {
        let instrument: super::Instrument = serde_json::from_value(json!({
            "id": "IPO1",
            "symbol": "NULLABLE",
            "isin": null,
            "start_at": null,
            "bond_series": null,
            "min_price": null,
            "max_price": null,
            "indicative_yield": null,
            "investor_types": [{"code": "IND", "description": null, "cutoff_price": null}],
            "order": {"status": "PLACED", "quantity": null, "price": null,
                "bids": [{"quantity": null, "price": null}]}
        }))
        .expect("nullable bid payload");
        assert_eq!(instrument.label(), "NULLABLE");
        assert_eq!(
            instrument.gsec_status(),
            super::BidStatus::Live("PLACED".into())
        );
        assert_eq!(instrument.min_price.to_bits(), 0.0_f64.to_bits());
        assert!(instrument.price_band().is_none());
        assert!(instrument.min_amount().is_none());
    }

    #[test]
    fn ipo_price_band_and_min_amount_follow_kite_web() {
        let instrument: super::Instrument = serde_json::from_value(json!({
            "symbol": "PRANAV",
            "status": "ongoing",
            "sub_type": "SME",
            "min_qty": 120,
            "investor_types": [
                {"code": "IND", "min_price": 118, "max_price": 124},
                {"code": "SHA", "min_price": 118, "max_price": 124}
            ],
            "orders": [
                {"status": "cancelled", "price": 124, "quantity": 120},
                {"status": "PLACED", "price": 124, "quantity": 240}
            ]
        }))
        .expect("ipo payload");
        assert!(instrument.is_open());
        assert!(instrument.is_sme());
        assert_eq!(instrument.price_band(), Some((118.0, 124.0)));
        assert_eq!(instrument.min_amount(), Some(14_880.0));
    }
}
