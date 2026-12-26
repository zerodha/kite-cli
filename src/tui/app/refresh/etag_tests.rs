use super::*;
use crate::tui::app::test_support::mock_app;
use crate::tui::event::AppEvent;
use httpmock::{Method::GET, MockServer};
use tokio::sync::mpsc::Receiver;

const TAG: &str = r#"W/"orders-1""#;

async fn read(app: &mut App, rx: &mut Receiver<AppEvent>, resource: Resource) {
    app.dispatch_snapshot(resource);
    app.on_event(rx.recv().await.unwrap());
}

#[tokio::test]
async fn a_304_refreshes_the_timestamp_without_replacing_rows_or_leaking_across_sessions() {
    let server = MockServer::start_async().await;
    let initial = server
        .mock_async(|when, then| {
            when.method(GET)
                .path("/orders")
                .header_missing("if-none-match");
            then.header("etag", TAG)
                .body(include_str!("../../../../mock_responses/orders.json"));
        })
        .await;
    let unchanged = server
        .mock_async(|when, then| {
            when.method(GET)
                .path("/orders")
                .header("if-none-match", TAG);
            then.status(304);
        })
        .await;
    let holdings = server
        .mock_async(|when, then| {
            when.method(GET)
                .path("/portfolio/holdings")
                .header_missing("if-none-match");
            then.json_body(serde_json::json!({"status":"success","data":[]}));
        })
        .await;

    let (mut app, mut rx) = mock_app(&server);
    read(&mut app, &mut rx, Orders).await;
    let generation = app.orders_gen;
    let id = app.orders.as_ref().unwrap()[0].order_id.clone();
    let slot = &mut app.refresh.slots[Orders as usize];
    slot.updated = Some(1);
    slot.stale = true;
    read(&mut app, &mut rx, Orders).await;
    assert_eq!(app.orders_gen, generation);
    assert_eq!(app.orders.as_ref().unwrap()[0].order_id, id);
    assert!(app.ticket_ready(Orders));
    read(&mut app, &mut rx, Holdings).await;
    let (mut next, mut rx) = mock_app(&server);
    read(&mut next, &mut rx, Orders).await;
    initial.assert_calls_async(2).await;
    unchanged.assert_async().await;
    holdings.assert_async().await;
}

#[tokio::test]
async fn changed_tags_replace_the_book_and_untagged_responses_stop_revalidation() {
    let server = MockServer::start_async().await;
    let (mut app, mut rx) = mock_app(&server);
    let second = r#""v2""#;
    for (sent, received) in [
        (None, Some(TAG)),
        (Some(TAG), Some(second)),
        (Some(second), None),
        (None, None),
    ] {
        let mock = server
            .mock_async(|when, then| {
                let when = when.method(GET).path("/orders");
                if let Some(tag) = sent {
                    when.header("if-none-match", tag);
                } else {
                    when.header_missing("if-none-match");
                }
                let then = then.json_body(serde_json::json!({"status":"success","data":[]}));
                if let Some(tag) = received {
                    then.header("etag", tag);
                }
            })
            .await;
        let generation = app.orders_gen;
        read(&mut app, &mut rx, Orders).await;
        mock.assert_async().await;
        mock.delete_async().await;
        assert_eq!(app.orders_gen, generation + 1);
        assert_eq!(
            app.refresh.slots[Orders as usize].etag,
            received.map(|s| kiteconnect::EntityTag::Http(s.into()))
        );
    }
}

#[tokio::test]
async fn an_unsolicited_304_or_bad_payload_cannot_seed_a_cache() {
    let server = MockServer::start_async().await;
    let (mut app, mut rx) = mock_app(&server);
    for code in [304, 200] {
        let mock = server
            .mock_async(|when, then| {
                when.method(GET)
                    .path("/orders")
                    .header_missing("if-none-match");
                then.status(code).header("etag", TAG).body("{}");
            })
            .await;
        read(&mut app, &mut rx, Orders).await;
        mock.assert_async().await;
        mock.delete_async().await;
        let slot = &app.refresh.slots[Orders as usize];
        assert!(slot.etag.is_none() && slot.stale && slot.updated.is_none());
        assert!(app.orders.is_none());
    }
}

#[tokio::test]
async fn a_write_during_alert_revalidation_keeps_the_follow_up_unconditional() {
    let server = MockServer::start_async().await;
    let fresh = server
        .mock_async(|when, then| {
            when.method(GET)
                .path("/alerts")
                .header_missing("if-none-match");
            then.header("etag", r#""alerts""#)
                .json_body(serde_json::json!({"status":"success","data":[]}));
        })
        .await;
    let unchanged = server
        .mock_async(|when, then| {
            when.method(GET)
                .path("/alerts")
                .header("if-none-match", r#""alerts""#);
            then.status(304);
        })
        .await;
    let (mut app, mut rx) = mock_app(&server);
    read(&mut app, &mut rx, Alerts).await;
    app.dispatch_snapshot(Alerts);
    let reply = rx.recv().await.unwrap();
    app.changed(Alerts);
    app.on_event(reply);
    let slot = &app.refresh.slots[Alerts as usize];
    assert!(slot.etag.is_none() && slot.ready(Instant::now()));
    read(&mut app, &mut rx, Alerts).await;
    fresh.assert_calls_async(2).await;
    unchanged.assert_async().await;
}

#[tokio::test]
async fn every_book_revalidates_its_own_snapshot_after_a_failed_read() {
    let server = MockServer::start_async().await;
    let (mut app, mut rx) = mock_app(&server);
    for resource in ALL {
        let (path, body) = match resource {
            Orders => (
                "/orders",
                include_str!("../../../../mock_responses/orders.json"),
            ),
            Positions => (
                "/portfolio/positions",
                include_str!("../../../../mock_responses/positions.json"),
            ),
            Holdings => (
                "/portfolio/holdings",
                include_str!("../../../../mock_responses/holdings.json"),
            ),
            Mf => (
                "/portfolio/holdings/mf",
                include_str!("../../../../mock_responses/mf_holdings.json"),
            ),
            Auctions => (
                "/portfolio/holdings/auctions",
                include_str!("../../../../mock_responses/auctions_list.json"),
            ),
            Margins => (
                "/user/margins",
                include_str!("../../../../mock_responses/margins.json"),
            ),
            Gtt => (
                "/gtt/triggers",
                include_str!("../../../../mock_responses/gtt_get_orders.json"),
            ),
            Alerts => (
                "/alerts",
                include_str!("../../../../mock_responses/alerts_get.json"),
            ),
        };
        let tag = format!(r#""{resource:?}""#);
        let initial = server
            .mock_async(|when, then| {
                when.method(GET)
                    .path(path)
                    .header_missing("x-if-none-match");
                then.header("x-etag", tag.as_str()).body(body);
            })
            .await;
        read(&mut app, &mut rx, resource).await;
        initial.assert_async().await;
        let i = resource as usize;
        assert_eq!(
            app.refresh.slots[i].etag,
            Some(kiteconnect::EntityTag::Kite(tag.clone()))
        );
        for status in [503, 304] {
            let mock = server
                .mock_async(|when, then| {
                    when.method(GET)
                        .path(path)
                        .header("x-if-none-match", tag.as_str());
                    if status == 304 {
                        then.header("x-status", "304");
                    } else {
                        then.status(status);
                    }
                })
                .await;
            read(&mut app, &mut rx, resource).await;
            mock.assert_async().await;
            mock.delete_async().await;
            let slot = &app.refresh.slots[i];
            assert_eq!(slot.stale, status == 503, "{resource:?}");
            assert_eq!(slot.etag, Some(kiteconnect::EntityTag::Kite(tag.clone())));
            if resource == Margins {
                assert_eq!(app.available_funds().is_some(), status == 304);
            }
        }
    }
    assert!(app.holdings_error.is_none() && app.bids.auctions_error.is_none());
    assert_eq!(app.alerts_gen, 1);
}
