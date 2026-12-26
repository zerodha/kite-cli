use super::{Catalog, Detail, Mutation, WatchId};
use crate::tui::data::{api_err, api_write_err};
use kiteconnect::KiteConnect;
use kiteconnect::Request;
use serde::Deserialize;

async fn call(client: &KiteConnect, request: Request) -> Result<serde_json::Value, String> {
    client.call(request).raw().await.map_err(api_err)
}

pub async fn fetch_catalog(client: &KiteConnect) -> Result<Catalog, String> {
    let value = call(client, Catalog::request()).await?;
    serde_json::from_value(value).map_err(|err| format!("bad marketwatch list payload: {err}"))
}

pub async fn fetch_detail(client: &KiteConnect, watch: &WatchId) -> Result<Detail, String> {
    let value = call(client, Detail::request(watch)?).await?;
    serde_json::from_value(value).map_err(|err| format!("bad marketwatch items payload: {err}"))
}

/// Sends a change and returns the ID of the watchlist it created, if any.
pub async fn apply(client: &KiteConnect, mutation: &Mutation) -> Result<Option<WatchId>, String> {
    #[derive(Deserialize)]
    struct Created {
        id: WatchId,
    }
    let value = client
        .call(mutation.request()?)
        .raw()
        .await
        .map_err(api_write_err)?;
    if !matches!(mutation, Mutation::Create { .. }) {
        return Ok(None);
    }
    serde_json::from_value::<Created>(value)
        .map(|created| Some(created.id))
        .map_err(|err| format!("created watchlist but the server returned no id: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::marketwatch::tests::{catalog_body, client, detail_body, response};
    use crate::tui::marketwatch::{GroupId, ItemId};
    use httpmock::prelude::*;
    use serde_json::json;

    #[tokio::test]
    async fn reads_go_to_api_paths_with_token_auth() {
        let server = MockServer::start();
        let catalog = server.mock(|when, then| {
            when.method(GET)
                .path("/api/marketwatch")
                .header("Authorization", "token key:token")
                .header("X-Kite-Version", "3.2.0")
                .header_missing("cookie")
                .header_missing("X-CSRFTOKEN");
            then.status(200).body(response(&catalog_body()));
        });
        let items = server.mock(|when, then| {
            when.method(GET)
                .path("/api/marketwatch/W1/items")
                .header("X-Kite-Version", "3.2.0");
            then.status(200).body(response(&detail_body()));
        });

        let client = client(&server);
        let parsed = fetch_catalog(&client).await.unwrap();
        assert_eq!(parsed.sections.len(), 2);
        assert_eq!(parsed.sections[0].items[0].id.as_str(), "W1");
        assert!(!parsed.sections[0].items[0].is_static);
        assert!(parsed.sections[0].items[1].is_static);
        assert_eq!(parsed.sections[1].items[0].name, "Long term");

        let detail = fetch_detail(&client, &WatchId::from("W1")).await.unwrap();
        assert_eq!(detail.name, "Core");
        assert_eq!(detail.groups.len(), 2);
        let rows = detail.rows();
        assert_eq!(rows.len(), 3, "groups flatten into one display list");
        assert_eq!(rows[0].id, ItemId::from("ITEM:a"));
        assert_eq!(rows[0].group, GroupId::from("GROUP:default"));
        assert_eq!(rows[2].tradingsymbol, "NIFTY 50");
        assert_eq!(rows[2].group, GroupId::from("GROUP:b"));
        assert!(rows[2].is_index());
        catalog.assert();
        items.assert();
    }

    #[tokio::test]
    async fn writes_send_the_forms_kite_web_sends() {
        let server = MockServer::start();
        let add = server.mock(|when, then| {
            when.method(POST)
                .path("/api/marketwatch/W1/items")
                .header("Authorization", "token key:token")
                .header("X-Kite-Version", "3.2.0")
                .body("exchange=NSE&tradingsymbol=WIPRO&weight=1.0003&group=GROUP%3Adefault");
            then.status(200).body(response(&json!({})));
        });
        let remove = server.mock(|when, then| {
            when.method(DELETE)
                .path("/api/marketwatch/W1/items/ITEM:a")
                .header("X-Kite-Version", "3.2.0");
            then.status(200).body(response(&json!(null)));
        });
        let reorder = server.mock(|when, then| {
            when.method(PUT)
                .path("/api/marketwatch/W1/items")
                .header("X-Kite-Version", "3.2.0")
                .body("GROUP%3Adefault=1&ITEM%3Aa=2&ITEM%3Ab=3&GROUP%3Ab=4&ITEM%3Ac=5");
            then.status(200).body(response(&json!({})));
        });
        let create = server.mock(|when, then| {
            when.method(POST)
                .path("/api/marketwatch")
                .header("X-Kite-Version", "3.2.0")
                .body("name=Swing&weight=2");
            then.status(200).body(response(&json!({"id": "W9"})));
        });
        let rename = server.mock(|when, then| {
            when.method(PUT)
                .path("/api/marketwatch/W1")
                .header("X-Kite-Version", "3.2.0")
                .body("name=Long+term");
            then.status(200).body(response(&json!({})));
        });
        let delete = server.mock(|when, then| {
            when.method(DELETE)
                .path("/api/marketwatch/W1")
                .header("X-Kite-Version", "3.2.0");
            then.status(200).body(response(&json!({})));
        });

        let client = client(&server);
        let watch = WatchId::from("W1");
        let detail: Detail = serde_json::from_value(detail_body()).unwrap();

        let mutations = [
            detail
                .add(&watch, Some(0), "NSE", "WIPRO", "NSE:WIPRO".into())
                .unwrap(),
            Mutation::Remove {
                watch: watch.clone(),
                item: ItemId::from("ITEM:a"),
                label: "NSE:INFY".into(),
            },
            Mutation::Reorder {
                watch: watch.clone(),
                form: detail.reorder_form(),
            },
            Mutation::Rename {
                watch: watch.clone(),
                name: "Long term".into(),
            },
            Mutation::Delete {
                watch,
                name: "Core".into(),
            },
        ];
        for mutation in &mutations {
            assert_eq!(apply(&client, mutation).await.unwrap(), None);
        }
        let swing = Mutation::Create {
            name: "Swing".into(),
            weight: 2,
        };
        assert_eq!(
            apply(&client, &swing).await.unwrap(),
            Some(WatchId::from("W9"))
        );

        add.assert();
        remove.assert();
        reorder.assert();
        create.assert();
        rename.assert();
        delete.assert();
    }
    #[tokio::test]
    async fn a_malformed_payload_is_an_error_not_an_empty_watchlist() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/api/marketwatch");
            then.status(200)
                .body(response(&json!({"not": "an array of sections"})));
        });
        let err = fetch_catalog(&client(&server)).await.unwrap_err();
        assert!(err.contains("bad marketwatch list payload"), "{err}");
    }

    #[tokio::test]
    async fn a_token_exception_surfaces_as_an_auth_error() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/api/marketwatch");
            then.status(403).body(
                json!({"status": "error", "message": "Invalid or expired session.",
                       "error_type": "TokenException"})
                .to_string(),
            );
        });
        let err = fetch_catalog(&client(&server)).await.unwrap_err();
        assert!(crate::app::errors::is_auth_error_text(&err), "{err}");
        assert!(err.contains("Invalid or expired session."), "{err}");
    }

    #[tokio::test]
    async fn a_server_error_message_reaches_the_caller_verbatim() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(POST).path("/api/marketwatch/W1/items");
            then.status(400).body(
                json!({"status": "error", "message": "Maximum 250 instruments per watchlist.",
                       "error_type": "InputException"})
                .to_string(),
            );
        });
        let detail: Detail = serde_json::from_value(detail_body()).unwrap();
        let add = detail
            .add(
                &WatchId::from("W1"),
                Some(0),
                "NSE",
                "WIPRO",
                "NSE:WIPRO".into(),
            )
            .unwrap();
        let err = apply(&client(&server), &add).await.unwrap_err();
        assert!(
            err.contains("Maximum 250 instruments per watchlist."),
            "{err}"
        );
    }

    #[tokio::test]
    async fn a_create_without_an_id_is_an_error() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(POST).path("/api/marketwatch");
            then.status(200).body(response(&json!({})));
        });
        let swing = Mutation::Create {
            name: "Swing".into(),
            weight: 1,
        };
        let err = apply(&client(&server), &swing).await.unwrap_err();
        assert!(err.contains("returned no id"), "{err}");
    }

    #[tokio::test]
    async fn only_a_timed_out_write_has_an_unknown_outcome() {
        let server = MockServer::start();
        let delay = std::time::Duration::from_millis(500);
        let add = server.mock(|when, then| {
            when.method(POST).path("/api/marketwatch/W1/items");
            then.delay(delay).status(200).body(response(&json!({})));
        });
        server.mock(|when, then| {
            when.method(GET).path("/api/marketwatch");
            then.delay(delay)
                .status(200)
                .body(response(&catalog_body()));
        });
        let client = KiteConnect::builder("key")
            .access_token(kiteconnect::AccessToken::new("token").unwrap())
            .base_url(server.base_url())
            .timeout(std::time::Duration::from_millis(100))
            .build()
            .unwrap();
        let detail: Detail = serde_json::from_value(detail_body()).unwrap();
        let mutation = detail
            .add(
                &WatchId::from("W1"),
                Some(0),
                "NSE",
                "WIPRO",
                "NSE:WIPRO".into(),
            )
            .unwrap();

        let err = apply(&client, &mutation).await.unwrap_err();
        assert!(
            err.starts_with(
                "outcome unknown; check the affected order, GTT, alert, position or watchlist \
                 before retrying: "
            ),
            "{err}"
        );
        assert!(!err.contains("retrying automatically"), "{err}");
        add.assert_calls(1);

        assert_eq!(
            fetch_catalog(&client).await.unwrap_err(),
            "Kite is slow to respond (request timed out); retrying automatically"
        );
    }
}
