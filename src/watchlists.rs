//! Kite's watchlists, called marketwatches in its API, as the CLI and TUI read
//! and change them.

use kiteconnect::Request;
use serde::{Deserialize, Deserializer};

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
    /// Returns an error if `watch` is empty or a dot segment (`.` or `..`).
    pub fn request(watch: &WatchId) -> Result<Request, String> {
        let watch = checked_segment(watch.as_str(), "watchlist ID")?;
        Ok(Request::get(format!("{PATH}/{watch}/items")).kite_version(API_VERSION))
    }

    /// # Errors
    /// Returns an error for a list that Kite curates.
    pub fn editable(&self) -> Result<(), String> {
        editable(self.is_static)
    }

    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.groups.iter().flat_map(|group| &group.items)
    }

    /// The mutation that adds an instrument at the end of the group holding
    /// row `index`.
    ///
    /// # Errors
    /// Returns an error if the watchlist has no group.
    pub fn add(
        &self,
        watch: &WatchId,
        index: usize,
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

    fn target_group(&self, index: usize) -> Option<&Group> {
        let mut base = 0;
        for group in &self.groups {
            if index < base + group.items.len() {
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
        let letters = |text: &str| {
            text.chars()
                .filter(|c| !c.is_whitespace())
                .flat_map(char::to_uppercase)
                .collect::<String>()
        };
        self.exchange.eq_ignore_ascii_case(exchange)
            && letters(&self.tradingsymbol) == letters(symbol)
    }
}

fn is_safe_segment_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b':')
}

fn encode_segment(raw: &str) -> String {
    let mut encoded = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if is_safe_segment_byte(byte) {
            encoded.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn checked_segment(raw: &str, kind: &str) -> Result<String, String> {
    if raw.is_empty() {
        return Err(format!("invalid {kind}: cannot be empty"));
    }
    if matches!(raw, "." | "..") {
        return Err(format!("invalid {kind}: cannot be {raw:?}"));
    }
    Ok(encode_segment(raw))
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

fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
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
    /// Returns an error if a watchlist or item ID is empty or a dot segment (`.` or `..`).
    pub fn request(&self) -> Result<Request, String> {
        let request = match self {
            Self::Add {
                watch,
                exchange,
                tradingsymbol,
                weight,
                group,
                ..
            } => {
                let watch = checked_segment(watch.as_str(), "watchlist ID")?;
                Request::post(format!("{PATH}/{watch}/items")).form([
                    ("exchange", exchange.clone()),
                    ("tradingsymbol", tradingsymbol.clone()),
                    ("weight", weight.to_string()),
                    ("group", group.to_string()),
                ])
            }
            Self::Remove { watch, item, .. } => {
                let watch = checked_segment(watch.as_str(), "watchlist ID")?;
                let item = checked_segment(&item.0, "watchlist item ID")?;
                Request::delete(format!("{PATH}/{watch}/items/{item}"))
            }
            Self::Reorder { watch, form } => {
                let watch = checked_segment(watch.as_str(), "watchlist ID")?;
                Request::put(format!("{PATH}/{watch}/items")).form(form.clone())
            }
            Self::Create { name, weight } => {
                Request::post(PATH).form([("name", name.clone()), ("weight", weight.to_string())])
            }
            Self::Rename { watch, name } => {
                let watch = checked_segment(watch.as_str(), "watchlist ID")?;
                Request::put(format!("{PATH}/{watch}")).form([("name", name.clone())])
            }
            Self::Delete { watch, .. } => {
                let watch = checked_segment(watch.as_str(), "watchlist ID")?;
                Request::delete(format!("{PATH}/{watch}"))
            }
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
            items: Vec::new(),
        };
        assert_eq!(empty.append_weight().to_bits(), 7.0001_f64.to_bits());
        assert_eq!(format!("{}", 1.0001_f64), "1.0001");
    }

    #[test]
    fn add_targets_the_selected_rows_group_then_the_first() {
        let detail: Detail = serde_json::from_value(json!({"groups": [
            {"id": "GROUP:default", "items": [{"id": "ITEM:a"}, {"id": "ITEM:b"}]},
            {"id": "GROUP:b", "items": [{"id": "ITEM:c"}]}
        ]}))
        .unwrap();
        assert_eq!(
            detail.target_group(2).map(|group| group.id.clone()),
            Some(GroupId::from("GROUP:b"))
        );
        assert_eq!(
            detail.target_group(1).map(|group| group.id.clone()),
            Some(GroupId::from("GROUP:default"))
        );
        assert_eq!(
            detail.target_group(99).map(|group| group.id.clone()),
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
        assert_eq!(checked_segment("W1", "watchlist ID").unwrap(), "W1");
        assert_eq!(
            checked_segment("ITEM:a", "watchlist item ID").unwrap(),
            "ITEM:a"
        );
        assert_eq!(
            checked_segment(r"x\..\..\..\orders\123", "watchlist ID").unwrap(),
            "x%5C..%5C..%5C..%5Corders%5C123"
        );
        assert_eq!(
            checked_segment("1/items/2#", "watchlist ID").unwrap(),
            "1%2Fitems%2F2%23"
        );
        assert_eq!(
            checked_segment("1?foo=bar", "watchlist ID").unwrap(),
            "1%3Ffoo%3Dbar"
        );
        assert_eq!(checked_segment(".\t.", "watchlist ID").unwrap(), ".%09.");
        assert_eq!(
            checked_segment("%2e%2e", "watchlist ID").unwrap(),
            "%252e%252e"
        );
        assert_eq!(
            checked_segment("a\r\nb", "watchlist ID").unwrap(),
            "a%0D%0Ab"
        );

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
