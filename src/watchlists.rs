//! Kite's watchlists, called marketwatches in its API, as the CLI and TUI read
//! and change them.

use crate::instruments::Instrument;
use crate::util::null_default;
use kiteconnect::Request;
use serde::{Deserialize, Deserializer};
use std::fmt::Write;

/// The version Kite web sends to these routes.
const API_VERSION: &str = "3.2.0";

const PATH: &str = "/api/marketwatch";

pub const WEIGHT_STEP: f64 = 0.0001;

fn editable(is_static: bool) -> Result<(), String> {
    if is_static {
        Err("this is a Kite-curated list, edit it in Kite Web first".to_string())
    } else {
        Ok(())
    }
}

macro_rules! server_id {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Deserialize)]
        pub struct $name(#[serde(deserialize_with = "server_id_text")] String);

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_string())
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

server_id!(WatchId, "A marketwatch's server ID.");
server_id!(GroupId, "A group's server ID, such as `GROUP:default`.");
server_id!(ItemId, "An item's server ID. Never an instrument token.");

impl WatchId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl ItemId {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(transparent)]
pub struct Catalog {
    pub sections: Vec<Section>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Section {
    #[serde(default)]
    pub items: Vec<Summary>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Summary {
    pub id: WatchId,
    #[serde(default, deserialize_with = "null_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_default")]
    pub is_static: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Detail {
    #[serde(default, deserialize_with = "null_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_default")]
    pub is_static: bool,
    #[serde(default)]
    pub groups: Vec<Group>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Group {
    #[serde(default)]
    pub id: GroupId,
    #[serde(default, deserialize_with = "null_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_default")]
    pub weight: f64,
    /// `COLOR_1` to `COLOR_8`, or empty without one.
    #[serde(default, deserialize_with = "null_default")]
    pub color: String,
    #[serde(default)]
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Item {
    #[serde(default)]
    pub id: ItemId,
    #[serde(default, deserialize_with = "null_default")]
    pub weight: f64,
    #[serde(default, deserialize_with = "null_default")]
    pub tradingsymbol: String,
    #[serde(default, deserialize_with = "null_default")]
    pub segment: String,
    #[serde(default, deserialize_with = "null_default")]
    pub exchange: String,
    #[serde(default, deserialize_with = "null_default")]
    pub instrument_token: u32,
}

impl Catalog {
    pub fn request() -> Request {
        Request::get(PATH).kite_version(API_VERSION)
    }

    pub fn summaries(&self) -> impl Iterator<Item = &Summary> {
        self.sections.iter().flat_map(|section| &section.items)
    }

    /// Finds a watchlist by name, ignoring case, or by its ID.
    ///
    /// # Errors
    /// Returns an error if several watchlists have the name.
    pub fn find(&self, query: &str) -> Result<Option<&Summary>, String> {
        let mut named = self
            .summaries()
            .filter(|summary| summary.name.eq_ignore_ascii_case(query));
        let Some(first) = named.next() else {
            return Ok(self
                .summaries()
                .find(|summary| summary.id.as_str() == query));
        };
        match named.count() {
            0 => Ok(Some(first)),
            more => Err(format!(
                "{} watchlists are named {query}, use the ID instead",
                more + 1
            )),
        }
    }
}

impl Summary {
    /// # Errors
    /// Returns an error for a list that Kite curates.
    pub fn editable(&self) -> Result<(), String> {
        editable(self.is_static)
    }

    /// The name, or the ID of a list without one.
    pub fn title(&self) -> &str {
        if self.name.is_empty() {
            self.id.as_str()
        } else {
            &self.name
        }
    }
}

impl Detail {
    /// # Errors
    /// Returns an error if the ID cannot be part of a path.
    pub fn request(watch: &WatchId) -> Result<Request, String> {
        Ok(Request::get(format!("{}/items", watch_path(watch)?)).kite_version(API_VERSION))
    }

    /// # Errors
    /// Returns an error for a list that Kite curates.
    pub fn editable(&self) -> Result<(), String> {
        editable(self.is_static)
    }

    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.groups.iter().flat_map(|group| &group.items)
    }

    /// The row that is `instrument`, under any name Kite lists it by.
    pub fn find(&self, instrument: &Instrument) -> Option<&Item> {
        self.items().find(|item| {
            is_listed_as(
                &item.exchange,
                &item.tradingsymbol,
                item.instrument_token,
                instrument,
            )
        })
    }

    /// The mutation that adds an instrument at the end of the group holding
    /// row `index`, or of the first group without a row.
    ///
    /// # Errors
    /// Returns an error if the watchlist has no group.
    pub fn add(
        &self,
        watch: &WatchId,
        index: Option<usize>,
        exchange: &str,
        tradingsymbol: &str,
        label: String,
    ) -> Result<Mutation, String> {
        let group = self
            .target_group(index)
            .ok_or("this watchlist has no group to add to")?;
        Ok(Mutation::Add {
            watch: watch.clone(),
            exchange: exchange.to_string(),
            tradingsymbol: tradingsymbol.to_string(),
            weight: group.append_weight(),
            group: group.id.clone(),
            label,
        })
    }

    fn target_group(&self, index: Option<usize>) -> Option<&Group> {
        let mut base = 0;
        for group in &self.groups {
            if index.is_some_and(|index| index < base + group.items.len()) {
                return Some(group);
            }
            base += group.items.len();
        }
        self.groups.first()
    }
}

impl Group {
    fn append_weight(&self) -> f64 {
        self.items.last().map_or(self.weight, |item| item.weight) + WEIGHT_STEP
    }
}

impl Item {
    /// Whether this is `symbol` on `exchange`, ignoring case and spaces.
    pub fn is(&self, exchange: &str, symbol: &str) -> bool {
        same_listing((&self.exchange, &self.tradingsymbol), (exchange, symbol))
    }
}

fn same_listing(one: (&str, &str), other: (&str, &str)) -> bool {
    let letters = |text: &str| {
        text.chars()
            .filter(|c| !c.is_whitespace())
            .flat_map(char::to_uppercase)
            .collect::<String>()
    };
    one.0.eq_ignore_ascii_case(other.0) && letters(one.1) == letters(other.1)
}

/// Whether a watchlist row is already `instrument`. The token of a contract
/// goes to a new one after it expires, so there it proves nothing.
pub fn is_listed_as(exchange: &str, symbol: &str, token: u32, instrument: &Instrument) -> bool {
    let contract = instrument
        .expiry
        .as_deref()
        .is_some_and(|expiry| !expiry.is_empty());
    let same_token = token == instrument.instrument_token;
    // Kite can leave out a row's exchange.
    let exchange = if exchange.is_empty() && same_token {
        &instrument.exchange
    } else {
        exchange
    };
    (same_token && !contract)
        || same_listing(
            (exchange, symbol),
            (&instrument.exchange, &instrument.tradingsymbol),
        )
}

/// An ID from Kite as one segment of a path, so that no ID can lead a request
/// to another route.
///
/// # Errors
/// Returns an error for an ID that cannot be a segment.
fn segment(id: &str) -> Result<String, String> {
    if matches!(id, "" | "." | "..") {
        return Err(format!("Kite sent an invalid watchlist ID: {id:?}"));
    }
    let mut segment = String::with_capacity(id.len());
    for byte in id.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b':' => {
                segment.push(char::from(byte));
            }
            _ => write!(segment, "%{byte:02X}").expect("writing to a String"),
        }
    }
    Ok(segment)
}

fn watch_path(watch: &WatchId) -> Result<String, String> {
    Ok(format!("{PATH}/{}", segment(&watch.0)?))
}

fn server_id_text<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Wire {
        Text(String),
        Number(i64),
    }
    Ok(match Wire::deserialize(deserializer)? {
        Wire::Text(text) => text,
        Wire::Number(number) => number.to_string(),
    })
}

#[derive(Debug, Clone)]
pub enum Mutation {
    Add {
        watch: WatchId,
        exchange: String,
        tradingsymbol: String,
        weight: f64,
        group: GroupId,
        label: String,
    },
    Remove {
        watch: WatchId,
        item: ItemId,
        label: String,
    },
    Reorder {
        watch: WatchId,
        form: Vec<(String, String)>,
    },
    Create {
        name: String,
        weight: usize,
    },
    Rename {
        watch: WatchId,
        name: String,
    },
    Delete {
        watch: WatchId,
        name: String,
    },
}

impl Mutation {
    /// The request Kite web sends for this change.
    ///
    /// # Errors
    /// Returns an error if an ID cannot be part of a path.
    pub fn request(&self) -> Result<Request, String> {
        let request = match self {
            Self::Add {
                watch,
                exchange,
                tradingsymbol,
                weight,
                group,
                ..
            } => Request::post(format!("{}/items", watch_path(watch)?)).form([
                ("exchange", exchange.clone()),
                ("tradingsymbol", tradingsymbol.clone()),
                ("weight", weight.to_string()),
                ("group", group.to_string()),
            ]),
            Self::Remove { watch, item, .. } => Request::delete(format!(
                "{}/items/{}",
                watch_path(watch)?,
                segment(&item.0)?
            )),
            Self::Reorder { watch, form } => {
                Request::put(format!("{}/items", watch_path(watch)?)).form(form.clone())
            }
            Self::Create { name, weight } => {
                Request::post(PATH).form([("name", name.clone()), ("weight", weight.to_string())])
            }
            Self::Rename { watch, name } => {
                Request::put(watch_path(watch)?).form([("name", name.clone())])
            }
            Self::Delete { watch, .. } => Request::delete(watch_path(watch)?),
        };
        Ok(request.kite_version(API_VERSION))
    }

    pub fn watch(&self) -> Option<&WatchId> {
        match self {
            Self::Add { watch, .. }
            | Self::Remove { watch, .. }
            | Self::Reorder { watch, .. }
            | Self::Rename { watch, .. }
            | Self::Delete { watch, .. } => Some(watch),
            Self::Create { .. } => None,
        }
    }

    pub fn refetches_detail(&self) -> bool {
        matches!(
            self,
            Self::Add { .. } | Self::Remove { .. } | Self::Reorder { .. } | Self::Rename { .. }
        )
    }

    pub fn changes_catalog(&self) -> bool {
        matches!(
            self,
            Self::Create { .. } | Self::Rename { .. } | Self::Delete { .. }
        )
    }

    pub fn verb(&self) -> &'static str {
        match self {
            Self::Add { .. } => "adding",
            Self::Remove { .. } => "removing",
            Self::Reorder { .. } => "reordering",
            Self::Create { .. } => "creating watchlist",
            Self::Rename { .. } => "renaming watchlist",
            Self::Delete { .. } => "deleting watchlist",
        }
    }

    pub fn done(&self) -> String {
        match self {
            Self::Add { label, .. } => format!("added {label}"),
            Self::Remove { label, .. } => format!("removed {label}"),
            Self::Reorder { .. } => "watchlist reordered".to_string(),
            Self::Create { name, .. } => format!("watchlist created: {name}"),
            Self::Rename { name, .. } => format!("watchlist renamed: {name}"),
            Self::Delete { name, .. } => format!("watchlist deleted: {name}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn append_weight_steps_past_the_last_item_or_the_empty_group() {
        let detail: Detail = serde_json::from_value(json!({
            "groups": [{"id": "GROUP:default", "weight": 1, "items": [
                {"id": "ITEM:a", "weight": 1.0001},
                {"id": "ITEM:b", "weight": 1.0002}
            ]}]
        }))
        .unwrap();
        assert_eq!(
            (detail.groups[0].append_weight()).to_bits(),
            1.0003_f64.to_bits()
        );
        let empty = Group {
            id: GroupId::from("GROUP:new"),
            name: "New".to_string(),
            weight: 7.0,
            color: String::new(),
            items: Vec::new(),
        };
        assert_eq!(empty.append_weight().to_bits(), 7.0001_f64.to_bits());
    }

    #[test]
    fn add_targets_the_selected_rows_group_then_the_first() {
        let detail: Detail = serde_json::from_value(json!({"groups": [
            {"id": "GROUP:default", "items": [{"id": "ITEM:a"}, {"id": "ITEM:b"}]},
            {"id": "GROUP:b", "items": [{"id": "ITEM:c"}]}
        ]}))
        .unwrap();
        assert_eq!(
            detail.target_group(Some(2)).map(|group| group.id.clone()),
            Some(GroupId::from("GROUP:b"))
        );
        assert_eq!(
            detail.target_group(Some(1)).map(|group| group.id.clone()),
            Some(GroupId::from("GROUP:default"))
        );
        assert_eq!(
            detail.target_group(Some(99)).map(|group| group.id.clone()),
            Some(GroupId::from("GROUP:default")),
            "a selection past the end falls back to the first group"
        );
    }

    #[test]
    fn a_list_is_found_by_name_before_id_and_never_by_a_shared_name() {
        let catalog: Catalog = serde_json::from_value(json!([
            {"name": "Mine", "items": [
                {"id": "W1", "name": "Core"},
                {"id": "W2", "name": "W1"},
                {"id": "W3", "name": "Twin"}
            ]},
            {"name": "More", "items": [{"id": 4, "name": "twin"}]}
        ]))
        .unwrap();
        let id = |query| {
            let found = catalog.find(query).unwrap();
            found.map(|summary| summary.id.to_string())
        };
        assert_eq!(id("core").as_deref(), Some("W1"));
        assert_eq!(id("W1").as_deref(), Some("W2"));
        assert_eq!(id("W3").as_deref(), Some("W3"));
        assert_eq!(id("4").as_deref(), Some("4"));
        assert_eq!(id("Nope"), None);
        let shared = catalog.find("Twin").unwrap_err();
        assert!(shared.contains("2 watchlists are named Twin"), "{shared}");
    }

    #[test]
    fn path_segments_encode_delimiters_and_reject_empty_or_dot_ids() {
        for (id, path) in [
            ("W1", "W1"),
            ("ITEM:a", "ITEM:a"),
            (r"x\..\..\..\orders\123", "x%5C..%5C..%5C..%5Corders%5C123"),
            ("1/items/2#", "1%2Fitems%2F2%23"),
            ("1?foo=bar", "1%3Ffoo%3Dbar"),
            (".\t.", ".%09."),
            ("%2e%2e", "%252e%252e"),
            ("a\r\nb", "a%0D%0Ab"),
        ] {
            assert_eq!(segment(id).as_deref(), Ok(path));
        }

        for invalid in ["", ".", ".."] {
            assert!(Detail::request(&WatchId::from(invalid)).is_err());
            assert!(
                Mutation::Delete {
                    watch: WatchId::from(invalid),
                    name: "x".into(),
                }
                .request()
                .is_err()
            );
            assert!(
                Mutation::Remove {
                    watch: WatchId::from("W1"),
                    item: ItemId::from(invalid),
                    label: "NSE:INFY".into(),
                }
                .request()
                .is_err()
            );
        }
    }

    #[tokio::test]
    async fn traversal_watch_id_stays_inside_marketwatch_path() {
        use httpmock::prelude::*;

        let server = MockServer::start();
        let orders = server.mock(|when, then| {
            when.method(DELETE).path("/orders/123");
            then.status(200).body(r#"{"status":"success","data":{}}"#);
        });
        let marketwatch = server.mock(|when, then| {
            when.method(DELETE)
                .path("/api/marketwatch/x%5C..%5C..%5C..%5Corders%5C123");
            then.status(200).body(r#"{"status":"success","data":{}}"#);
        });

        let client = kiteconnect::KiteConnect::builder("key")
            .access_token(kiteconnect::AccessToken::new("token").unwrap())
            .base_url(server.base_url())
            .build()
            .unwrap();
        let request = Mutation::Delete {
            watch: WatchId::from(r"x\..\..\..\orders\123"),
            name: "evil".into(),
        }
        .request()
        .unwrap();
        client.call(request).raw().await.unwrap();

        orders.assert_calls(0);
        marketwatch.assert_calls(1);
    }
}
