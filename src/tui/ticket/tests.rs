use super::{
    ConversionField, ModifyTarget, PendingAction, PositionConversionState, SeenOrder, TicketField,
    TicketKind, TicketState, build_confirm, build_position_conversion_confirm, conversion_target,
    edit_numeric, edit_signed_numeric, gtt_default_trigger_percent, gtt_seed_trigger,
    gtt_wire_form, position_conversion_choices, step_legs, step_price, step_qty,
    step_signed_number, wire_form,
};
use crate::tui::app::{Side, product_label_index};
use crate::tui::data::Position;
use crate::tui::form::{ControlIntent, FormViewport};
use crate::tui::text_input::TextInput;
use crossterm::event::KeyCode;
use kiteconnect::{OrderType, Variety};
use proptest::prelude::*;

fn ticket() -> TicketState {
    TicketState {
        side: Side::Buy,
        exchange: "NSE".to_string(),
        tradingsymbol: "INFY".to_string(),
        instrument_token: 408_065,
        modify: None,
        kind: TicketKind::Regular,
        qty: "10".into(),
        price: "1523.40".into(),
        trigger: "".into(),
        gtt_price_is_default: false,
        gtt_oco: false,
        gtt_single_is_target: false,
        gtt_trailing: false,
        trailing_points: "".into(),
        trigger2: "".into(),
        price2: "".into(),
        qty2: "".into(),
        order_type: OrderType::Limit,
        product: 0,  // CNC
        validity: 0, // DAY
        validity_ttl: 0,
        focus: TicketField::Quantity,
        issue: None,
        viewport: FormViewport::default(),
        tick_size: 0.05,
        lot_size: 1,
        freeze_quantity: None,
        max_order_quantity: None,
        autoslice: false,
        market_protection: false,
        variety: 0,
        before_cover: None,
        iceberg_legs: "2".into(),
        fno_quantity_key: None,
        closing: None,
    }
}

fn conversion_position() -> Position {
    {
        let mut row = crate::tui::data::test_models::position();
        row.tradingsymbol = "INFY".to_string();
        row.exchange = "NSE".to_string();
        row.instrument_token = 408_065;
        row.product = "CNC".to_string();
        row.overnight_quantity = -30;
        row.day_buy_quantity = 10;
        row.day_sell_quantity = 40;
        row.quantity = -60;
        row.average_price = 1500.0;
        row.last_price = 1523.4;
        row.close_price = 1510.0;
        row.pnl = 0.0;
        row.realised = 0.0;
        row.multiplier = 1.0;
        row
    }
}

#[test]
fn conversion_uses_the_selected_bucket_sign_and_web_payload() {
    let position = conversion_position();
    let choices = position_conversion_choices(&position);
    assert_eq!(choices.len(), 2);
    assert_eq!(choices[0].signed_quantity, -30);
    assert_eq!(choices[1].signed_quantity, -30);

    let mut state = PositionConversionState::new(&position, 1).expect("convertible");
    state.selected = 1;
    state.qty = "20".into();
    let confirm = build_position_conversion_confirm(&state).expect("valid conversion");
    let PendingAction::ConvertPosition { form } = confirm.action else {
        panic!("expected conversion action");
    };
    assert_eq!(
        form,
        vec![
            ("exchange".to_string(), "NSE".to_string()),
            ("tradingsymbol".to_string(), "INFY".to_string()),
            ("transaction_type".to_string(), "SELL".to_string()),
            ("position_type".to_string(), "overnight".to_string()),
            ("quantity".to_string(), "20".to_string()),
            ("old_product".to_string(), "CNC".to_string()),
            ("new_product".to_string(), "MIS".to_string()),
        ]
    );
}

#[test]
fn conversion_target_matches_cash_and_derivative_products() {
    assert_eq!(conversion_target("CNC", "NSE"), "MIS");
    assert_eq!(conversion_target("MIS", "BSE"), "CNC");
    assert_eq!(conversion_target("MIS", "NFO"), "NRML");
}

#[test]
fn auction_confirm_is_an_invariant_sell_cnc_limit_day_order() {
    let mut state = ticket();
    state.side = Side::Buy;
    state.kind = TicketKind::Auction {
        auction_number: "AUC-42".to_string(),
    };
    state.qty = "7".into();
    state.price = "1523.40".into();
    let confirm = build_confirm(&state, None, 0).expect("auction confirmation");
    assert!(matches!(
        confirm.action,
        PendingAction::Place {
            variety: Variety::Auction,
            ..
        }
    ));
    assert_eq!(
        wire_form(&confirm.action),
        [
            ("auction_number", "AUC-42"),
            ("exchange", "NSE"),
            ("order_type", "LIMIT"),
            ("price", "1523.4"),
            ("product", "CNC"),
            ("quantity", "7"),
            ("tradingsymbol", "INFY"),
            ("transaction_type", "SELL"),
            ("validity", "DAY"),
        ]
        .map(|(key, value)| (key.to_string(), value.to_string()))
    );
}

#[test]
fn auction_confirm_rejects_quantity_above_instrument_maximum() {
    let mut state = ticket();
    state.kind = TicketKind::Auction {
        auction_number: "AUC-42".to_string(),
    };
    state.qty = "7".into();
    state.price = "1523.40".into();
    state.max_order_quantity = Some(6);

    assert_eq!(
        build_confirm(&state, None, 0).unwrap_err().message,
        "quantity 7 exceeds max order quantity 6"
    );
}

#[test]
fn builds_limit_order_form() {
    let confirm = build_confirm(&ticket(), None, 0).unwrap();
    let form = wire_form(&confirm.action);
    let get = |key: &str| form.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    assert_eq!(get("exchange"), Some("NSE"));
    assert_eq!(get("transaction_type"), Some("BUY"));
    assert_eq!(get("order_type"), Some("LIMIT"));
    assert_eq!(get("quantity"), Some("10"));
    assert_eq!(get("price"), Some("1523.4"));
    assert_eq!(get("trigger_price"), None);
}

#[test]
fn builds_automatic_amo_regular_and_other_varieties() {
    let confirm = build_confirm(&ticket(), None, 0).unwrap();
    assert!(matches!(
        confirm.action,
        PendingAction::Place {
            variety: Variety::Regular,
            ..
        }
    ));
    assert!(!super::ticket_varieties("NSE").contains(&"amo"));

    let mut protected = ticket();
    protected.order_type = OrderType::Market;
    protected.market_protection = true;
    let form = wire_form(&build_confirm(&protected, None, 0).unwrap().action);
    assert!(
        form.iter()
            .any(|(key, value)| { key == "market_protection" && value == "-1" })
    );

    let mut cover = ticket();
    cover.variety = 2;
    cover.trigger = "1500.00".into();
    cover.validity = 2;
    let confirm = build_confirm(&cover, None, 0).unwrap();
    assert!(matches!(
        confirm.action,
        PendingAction::Place {
            variety: Variety::Co,
            ..
        }
    ));
    let form = wire_form(&confirm.action);
    let get = |key: &str| form.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    assert_eq!(get("product"), Some("MIS"));
    assert_eq!(get("validity"), Some("DAY"));
    assert_eq!(get("trigger_price"), Some("1500"));
}

#[test]
fn a_review_shows_every_value_the_request_sends_and_nothing_else() {
    const ROWS: [(&str, &str); 15] = [
        ("exchange", "Symbol"),
        ("tradingsymbol", "Symbol"),
        ("transaction_type", "Side"),
        ("quantity", "Qty"),
        ("order_type", "Type"),
        ("price", "Type"),
        ("trigger_price", "Type"),
        ("product", "Product"),
        ("validity", "Validity"),
        ("validity_ttl", "Validity"),
        ("iceberg_legs", "Iceberg"),
        ("iceberg_quantity", "Iceberg"),
        ("autoslice", "Autoslice"),
        ("market_protection", "Protection"),
        ("auction_number", "Auction"),
    ];
    let mut states = Vec::new();
    for order_type in crate::tui::app::ORDER_TYPES {
        for side in [Side::Buy, Side::Sell] {
            for (variety, validity, autoslice) in [
                (0, 0, true),
                (0, 1, false),
                (0, 2, false),
                (1, 2, true),
                (2, 0, true),
            ] {
                let mut state = ticket();
                state.side = side;
                state.order_type = order_type;
                state.trigger = "1523.40".into();
                state.market_protection = true;
                state.variety = variety;
                state.qty = "100".into();
                state.validity = validity;
                state.autoslice = autoslice;
                if (variety != 1 || crate::orders::needs_price(order_type))
                    && (variety != 2 || !crate::orders::is_stop(order_type))
                {
                    states.push(state);
                }
            }
            for from in crate::tui::app::ORDER_TYPES {
                for quantity_editable in [true, false] {
                    let mut state = ticket();
                    state.side = side;
                    state.order_type = order_type;
                    state.trigger = "1523.40".into();
                    state.modify = Some(ModifyTarget {
                        parent_order_id: None,
                        order_id: "1".into(),
                        variety: "regular".into(),
                        quantity_editable,
                        seen: SeenOrder::default(),
                        order_type: from,
                        product: "MTF".into(),
                        validity: "TTL 5m".into(),
                    });
                    states.push(state);
                }
            }
        }
    }
    let mut auction = ticket();
    auction.kind = TicketKind::Auction {
        auction_number: "AUC-42".into(),
    };
    states.push(auction);

    for state in states {
        let review = build_confirm(&state, None, 0).unwrap();
        let form = wire_form(&review.action);
        let shown = |row: &str| {
            let line = review.lines.iter().find(|(key, _)| key == row);
            line.map(|(_, value)| value.as_str())
        };
        for (key, value) in &form {
            let row = ROWS
                .iter()
                .find(|(field, _)| field == key)
                .unwrap_or_else(|| panic!("the review has no row for {key}"))
                .1;
            let expected = match key.as_str() {
                "market_protection" => "automatic",
                "autoslice" => "on",
                _ => value,
            };
            let text = shown(row).unwrap_or_else(|| panic!("{key} is sent but not shown"));
            assert!(text.contains(expected), "{key}={value} shown as {text:?}");
        }
        for row in ["Qty", "Product", "Validity", "Iceberg", "Autoslice"] {
            let sent = ROWS
                .iter()
                .any(|(field, name)| *name == row && form.iter().any(|(key, _)| key == field));
            if let Some(text) = shown(row) {
                assert_ne!(sent, text.ends_with("(unchanged)"), "{row} {text:?}");
            }
        }
    }
}

#[test]
fn a_quantity_too_large_to_send_is_refused() {
    let mut state = ticket();
    state.qty = u64::MAX.to_string().into();
    assert_eq!(
        build_confirm(&state, None, 0).unwrap_err().message,
        "quantity must be a positive integer"
    );
}

#[test]
fn existing_amo_order_keeps_amo_modify_endpoint() {
    let mut state = ticket();
    state.modify = Some(ModifyTarget {
        parent_order_id: None,
        order_id: "AMO-1".to_string(),
        variety: "amo".to_string(),
        quantity_editable: true,
        seen: SeenOrder::default(),
        order_type: OrderType::Limit,
        product: "CNC".to_string(),
        validity: "DAY".to_string(),
    });
    let confirm = build_confirm(&state, None, 0).expect("AMO modify remains valid");
    let PendingAction::Modify {
        variety, order_id, ..
    } = confirm.action
    else {
        panic!("expected AMO modify action");
    };
    assert_eq!(variety, Variety::Amo);
    assert_eq!(order_id, "AMO-1");
}

#[test]
fn iceberg_modify_locks_and_omits_quantity() {
    let mut state = ticket();
    state.modify = Some(ModifyTarget {
        parent_order_id: None,
        order_id: "OID1".to_string(),
        variety: "iceberg".to_string(),
        quantity_editable: false,
        seen: SeenOrder::default(),
        order_type: OrderType::Limit,
        product: "CNC".to_string(),
        validity: "DAY".to_string(),
    });
    assert!(!state.quantity_editable());
    assert!(!state.visible_fields().contains(&TicketField::Quantity));
    let confirm = build_confirm(&state, None, 0).unwrap();
    let form = wire_form(&confirm.action);
    assert!(!form.iter().any(|(key, _)| key == "quantity"));
}

#[test]
fn modify_form_omits_validity_and_field_is_locked() {
    let mut state = ticket();
    state.modify = Some(ModifyTarget {
        parent_order_id: None,
        order_id: "241010000123456".to_string(),
        variety: "regular".to_string(),
        quantity_editable: true,
        seen: SeenOrder::default(),
        order_type: OrderType::Limit,
        product: "CNC".to_string(),
        validity: "DAY".to_string(),
    });
    state.validity = 1; // IOC
    assert_eq!(
        state.visible_fields(),
        [
            TicketField::Quantity,
            TicketField::OrderType,
            TicketField::Price
        ]
    );
    let confirm = build_confirm(&state, None, 0).unwrap();
    let form = wire_form(&confirm.action);
    assert!(
        !form.iter().any(|(k, _)| k == "validity"),
        "modify form must not send validity"
    );
    assert!(
        !form.iter().any(|(k, _)| k == "product"),
        "modify form must not send product"
    );
}

#[test]
fn modify_locks_product_and_keeps_original() {
    let mut state = ticket();
    state.exchange = "NFO".to_string();
    state.modify = Some(ModifyTarget {
        parent_order_id: None,
        order_id: "241010000123456".to_string(),
        variety: "regular".to_string(),
        quantity_editable: true,
        seen: SeenOrder::default(),
        order_type: OrderType::Limit,
        product: "NRML".to_string(),
        validity: "DAY".to_string(),
    });
    let confirm = build_confirm(&state, None, 0).unwrap();
    assert!(
        confirm
            .lines
            .iter()
            .any(|(k, v)| k == "Product" && v == "NRML (unchanged)"),
        "modify review must show the original product"
    );
    let form = wire_form(&confirm.action);
    assert!(!form.iter().any(|(k, _)| k == "product"));
}

#[test]
fn rejects_limit_without_price() {
    let mut state = ticket();
    state.price = "".into();
    assert!(build_confirm(&state, None, 0).is_err());
}

#[test]
fn market_order_omits_price() {
    let mut state = ticket();
    state.order_type = OrderType::Market;
    state.price = "999".into();
    let confirm = build_confirm(&state, None, 0).unwrap();
    let form = wire_form(&confirm.action);
    assert!(!form.iter().any(|(k, _)| k == "price"));
}

#[test]
fn market_and_sl_m_focus_skip_disabled_price_fields() {
    let mut market = ticket();
    market.order_type = OrderType::Market;
    market.focus = TicketField::OrderType;
    market.move_focus(1);
    assert_eq!(
        market.focus,
        TicketField::Product,
        "MARKET skips price and trigger"
    );

    let mut sl_m = ticket();
    sl_m.order_type = OrderType::SlM;
    sl_m.focus = TicketField::OrderType;
    sl_m.move_focus(1);
    assert_eq!(
        sl_m.focus,
        TicketField::Trigger,
        "SL-M skips price but keeps trigger"
    );
}

#[test]
fn rejects_qty_not_multiple_of_lot() {
    let mut state = ticket();
    state.lot_size = 400;
    state.qty = "500".into();
    let err = build_confirm(&state, None, 0).unwrap_err().message;
    assert_eq!(err, "quantity must be a multiple of lot size 400");
    state.qty = "800".into();
    assert!(build_confirm(&state, None, 0).is_ok());
}

#[test]
fn rejects_price_off_tick() {
    let mut state = ticket();
    state.price = "1523.43".into(); // not a 0.05 multiple
    let err = build_confirm(&state, None, 0).unwrap_err().message;
    assert_eq!(err, "price must be a multiple of tick size 0.05");
}

#[test]
fn seeds_qty_one_lot_when_unspecified() {
    assert_eq!(super::seed_qty(0, 1), "1");
    assert_eq!(super::seed_qty(0, 75), "75");
    assert_eq!(super::seed_qty(-5, 50), "50");
    assert_eq!(super::seed_qty(0, 0), "1");
    assert_eq!(super::seed_qty(150, 75), "150");
}

#[test]
fn rejects_exchange_invalid_product() {
    let mut state = ticket();
    state.product = 2; // NRML
    let err = build_confirm(&state, None, 0).unwrap_err().message;
    assert!(err.contains("NRML"), "unexpected error: {err}");
    state.product = 0;
    assert!(build_confirm(&state, None, 0).is_ok());
    let mut gtt = gtt_ticket();
    gtt.exchange = "NFO".to_string();
    gtt.product = 3; // MTF
    assert!(build_confirm(&gtt, Some(1523.40), 0).is_err());
}

#[test]
fn steps_qty_by_lot() {
    assert_eq!(step_qty("", 400, 1), "400"); // empty seeds one lot
    assert_eq!(step_qty("", 400, -1), "400"); // never below one lot
    assert_eq!(step_qty("400", 400, 1), "800");
    assert_eq!(step_qty("800", 400, -1), "400");
    assert_eq!(step_qty("400", 400, -1), "400"); // clamps at one lot
    assert_eq!(step_qty("10", 1, 1), "11");
}

#[test]
fn steps_price_by_tick() {
    assert_eq!(step_price("1523.40", 0.05, 1, 0.0), "1523.45");
    assert_eq!(step_price("1523.40", 0.05, -1, 0.0), "1523.35");
    assert_eq!(step_price("1523.43", 0.05, 1, 0.0), "1523.50");
    assert_eq!(step_price("", 0.05, 1, 1071.72), "1071.70");
    assert_eq!(step_price("", 0.05, 1, 0.0), "0.05");
    assert_eq!(step_price("95.0000", 0.0025, 1, 0.0), "95.0025");
    assert_eq!(step_price("95.0000", 0.0025, -1, 0.0), "94.9975");
}

#[test]
fn signed_alert_steps_cross_zero_without_clamping() {
    assert_eq!(step_signed_number("-50", 0.05, 1, 0.0), "-49.95");
    assert_eq!(step_signed_number("-50", 0.05, -1, 0.0), "-50.05");
    assert_eq!(step_signed_number("-0.05", 0.05, 1, 0.0), "0.00");
}

fn gtt_ticket() -> TicketState {
    let mut state = ticket();
    state.kind = TicketKind::Gtt { modify: None };
    state.trigger = "1500.00".into();
    state
}

#[test]
fn gtt_builds_wire_format_form() {
    let confirm = build_confirm(&gtt_ticket(), Some(1523.40), 0).unwrap();
    assert!(matches!(confirm.action, PendingAction::PlaceGtt { .. }));
    let (kind, condition, orders) = gtt_wire_form(&confirm.action);
    assert_eq!(kind, "single");
    assert_eq!(condition["exchange"], "NSE");
    assert_eq!(condition["tradingsymbol"], "INFY");
    assert_eq!(condition["trigger_values"][0], 1500.0);
    assert_eq!(condition["last_price"], 1523.40);

    assert_eq!(orders[0]["transaction_type"], "BUY");
    assert_eq!(orders[0]["quantity"], 10);
    assert_eq!(orders[0]["order_type"], "LIMIT");
    assert_eq!(orders[0]["price"], 1523.40);
    assert!(confirm.preview_request.is_none());
}

#[test]
fn gtt_trailing_single_builds_kite_web_wire_format() {
    let mut state = gtt_ticket();
    state.side = Side::Sell;
    state.gtt_trailing = true;
    state.trailing_points = "2.00".into();
    let confirm = build_confirm(&state, Some(1523.40), 0).unwrap();
    assert!(matches!(confirm.action, PendingAction::PlaceGtt { .. }));
    let (kind, condition, _) = gtt_wire_form(&confirm.action);
    assert_eq!(kind, "trailing-single");
    assert_eq!(condition["trailing_points"], serde_json::json!([2.0]));
}

#[test]
fn gtt_trailing_rejects_buy_and_missing_points() {
    let mut state = gtt_ticket();
    state.gtt_trailing = true;
    state.trailing_points = "2.00".into();
    assert!(build_confirm(&state, Some(1523.40), 0).is_err());
    state.side = Side::Sell;
    state.trailing_points = TextInput::default();
    assert!(build_confirm(&state, Some(1523.40), 0).is_err());
}

#[test]
fn trailing_points_reject_numeric_overflow() {
    let mut state = gtt_ticket();
    state.side = Side::Sell;
    state.gtt_trailing = true;
    state.trailing_points = "9".repeat(400).into();
    let issue = build_confirm(&state, Some(1523.40), 0).unwrap_err();
    assert_eq!(issue.field, Some(TicketField::TrailPoints));
    assert_eq!(issue.message, "trailing points must be a positive number");
}

#[test]
fn gtt_rejects_intraday_product_and_emits_delivery() {
    let mut state = gtt_ticket();
    state.product = 1; // MIS
    let err = build_confirm(&state, Some(1523.40), 0).unwrap_err().message;
    assert!(err.contains("MIS"), "unexpected error: {err}");
    state.product = 0; // CNC
    let confirm = build_confirm(&state, Some(1523.40), 0).unwrap();
    assert!(matches!(confirm.action, PendingAction::PlaceGtt { .. }));
    let (_, _, orders) = gtt_wire_form(&confirm.action);
    assert_eq!(orders[0]["product"], "CNC");
}

#[test]
fn gtt_requires_trigger() {
    let mut state = gtt_ticket();
    state.trigger = "".into();
    assert!(build_confirm(&state, None, 0).is_err());
}

#[test]
fn gtt_modify_targets_trigger_id() {
    let mut state = gtt_ticket();
    state.kind = TicketKind::Gtt {
        modify: Some(123_456_789.into()),
    };
    let confirm = build_confirm(&state, Some(1523.40), 0).unwrap();
    match confirm.action {
        super::PendingAction::ModifyGtt { trigger_id, .. } => {
            assert_eq!(trigger_id, 123_456_789);
        }
        _ => panic!("expected modify-GTT action"),
    }
}

#[test]
fn build_confirm_stamps_preview_seq_only_for_place() {
    let confirm = build_confirm(&ticket(), None, 42).unwrap();
    assert!(matches!(confirm.action, PendingAction::Place { .. }));
    assert_eq!(confirm.preview_seq, Some(42));
    assert!(confirm.preview_request.is_some());

    let mut modify = ticket();
    modify.modify = Some(super::ModifyTarget {
        parent_order_id: None,
        order_id: "X1".to_string(),
        variety: "regular".to_string(),
        quantity_editable: true,
        seen: SeenOrder::default(),
        order_type: OrderType::Limit,
        product: "CNC".to_string(),
        validity: "DAY".to_string(),
    });
    let confirm = build_confirm(&modify, None, 42).unwrap();
    assert!(matches!(confirm.action, PendingAction::Modify { .. }));
    assert_eq!(confirm.preview_seq, None);

    let confirm = build_confirm(&gtt_ticket(), Some(1523.40), 42).unwrap();
    assert!(matches!(confirm.action, PendingAction::PlaceGtt { .. }));
    assert_eq!(confirm.preview_seq, None);
}

#[test]
fn a_gtt_is_refused_without_a_live_price() {
    for state in [gtt_ticket(), oco_ticket()] {
        for ltp in [None, Some(0.0), Some(f64::NAN), Some(f64::INFINITY)] {
            let issue = build_confirm(&state, ltp, 0).unwrap_err();
            assert_eq!(
                issue.message,
                format!(
                    "no live price for {} yet; try again in a moment",
                    state.label()
                )
            );
            assert_eq!(issue.field, None);
        }
        assert!(build_confirm(&state, Some(1523.40), 0).is_ok());
    }
}

#[test]
fn a_modify_to_market_or_sl_m_sends_market_protection() {
    use OrderType::{Limit, Market, Sl, SlM};
    for (from, to, sent, review) in [
        (Limit, Market, Some("-1"), Some("automatic")),
        (Limit, SlM, Some("-1"), Some("automatic")),
        (Sl, Market, Some("-1"), Some("automatic")),
        (Sl, SlM, Some("-1"), Some("automatic")),
        (SlM, Market, Some("-1"), Some("automatic")),
        // Kite keeps the protection an order already has.
        (Market, Market, None, Some("unchanged")),
        (SlM, SlM, None, Some("unchanged")),
        (Market, Limit, None, None),
        (Limit, Sl, None, None),
    ] {
        let mut state = ticket();
        state.trigger = "1500.00".into();
        state.order_type = from;
        state.market_protection = true;
        state.modify = Some(ModifyTarget {
            parent_order_id: None,
            order_id: "1".to_string(),
            variety: "regular".to_string(),
            quantity_editable: true,
            seen: SeenOrder::default(),
            order_type: from,
            product: "CNC".to_string(),
            validity: "DAY".to_string(),
        });
        let option = crate::tui::app::ORDER_TYPES
            .iter()
            .position(|t| *t == to)
            .unwrap();
        state.select(
            TicketField::OrderType,
            ControlIntent::Option(option),
            NO_SEED,
        );
        let confirm = build_confirm(&state, None, 0).unwrap();
        let form = wire_form(&confirm.action);
        let get = |rows: &[(String, String)], key: &str| {
            rows.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
        };
        assert_eq!(
            get(&form, "market_protection").as_deref(),
            sent,
            "{from} to {to}"
        );
        assert_eq!(
            get(&confirm.lines, "Protection").as_deref(),
            review,
            "{from} to {to}"
        );
    }
}

#[test]
fn only_a_cash_modify_to_market_offers_the_closing_auction() {
    for (exchange, product, to, offered) in [
        ("NSE", 0, OrderType::Market, true),
        ("NSE", 0, OrderType::SlM, false),
        ("NFO", 2, OrderType::Market, false),
    ] {
        let mut state = ticket();
        state.exchange = exchange.to_string();
        state.product = product;
        state.trigger = "1500.00".into();
        state.order_type = to;
        state.market_protection = false;
        state.modify = Some(ModifyTarget {
            parent_order_id: None,
            order_id: "1".to_string(),
            variety: "regular".to_string(),
            quantity_editable: true,
            seen: SeenOrder::default(),
            order_type: OrderType::Limit,
            product: "CNC".to_string(),
            validity: "DAY".to_string(),
        });
        assert_eq!(
            state.visible_fields().contains(&TicketField::Protection),
            offered,
            "{exchange} {to}"
        );
        let form = wire_form(&build_confirm(&state, None, 0).unwrap().action);
        assert_eq!(
            form.iter().any(|(key, _)| key == "market_protection"),
            !offered,
            "{exchange} {to}"
        );
    }
}

/// A contract, because a stock takes no BUY OCO.
fn oco_ticket() -> TicketState {
    let mut state = gtt_ticket();
    state.exchange = "NFO".to_string();
    state.tradingsymbol = "INFY26DECFUT".to_string();
    state.product = product_label_index("NRML");
    state.gtt_oco = true;
    state.trigger = "1550.00".into();
    state.price = "1551.00".into();
    state.trigger2 = "1500.00".into();
    state.price2 = "1499.00".into();
    state.qty2 = "5".into();
    state
}

#[test]
fn gtt_oco_builds_two_leg_form() {
    let confirm = build_confirm(&oco_ticket(), Some(1523.40), 0).unwrap();
    let line = |key: &str| {
        confirm
            .lines
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .unwrap()
    };
    assert_eq!(line("Stop loss"), "trg 1550 @ 1551 qty 10");
    assert_eq!(line("Target"), "trg 1500 @ 1499 qty 5");
    assert!(matches!(confirm.action, PendingAction::PlaceGtt { .. }));
    let (kind, condition, orders) = gtt_wire_form(&confirm.action);
    assert_eq!(kind, "two-leg");
    let triggers = condition["trigger_values"].as_array().unwrap();
    assert_eq!(triggers.len(), 2);
    assert_eq!(triggers[0], 1500.0);
    assert_eq!(triggers[1], 1550.0);

    let legs = orders.as_array().unwrap();
    assert_eq!(legs.len(), 2);
    assert_eq!(legs[0]["price"], 1499.0);
    assert_eq!(legs[0]["quantity"], 5);
    assert_eq!(legs[1]["price"], 1551.0);
    assert_eq!(legs[1]["quantity"], 10);
    for leg in legs {
        assert_eq!(leg["transaction_type"], "BUY");
        assert_eq!(leg["order_type"], "LIMIT");
        assert_eq!(leg["product"], "NRML");
    }
    assert!(confirm.preview_request.is_none());
}

#[test]
fn a_stock_takes_a_sell_oco_but_no_buy_oco() {
    for exchange in ["NSE", "BSE"] {
        for product in ["CNC", "MTF"] {
            let mut state = oco_ticket();
            state.exchange = exchange.to_string();
            state.product = product_label_index(product);
            let issue = build_confirm(&state, Some(1523.40), 0).unwrap_err();
            assert_eq!(
                issue.field,
                Some(TicketField::GttType),
                "{exchange} {product}"
            );
            assert!(issue.message.contains("BUY OCO"), "{}", issue.message);
            state.issue = Some(issue);
            state.select(TicketField::Side, ControlIntent::Option(1), NO_SEED);
            assert!(state.issue.is_none(), "changing the side answers the issue");
            build_confirm(&state, Some(1523.40), 0).unwrap();
            state.select(TicketField::Side, ControlIntent::Option(0), NO_SEED);
            state.gtt_oco = false;
            build_confirm(&state, Some(1523.40), 0).unwrap();
        }
    }
}

#[test]
fn gtt_trailing_oco_uses_trailing_two_leg_type() {
    let mut state = oco_ticket();
    state.select(TicketField::Side, ControlIntent::Option(1), NO_SEED);
    state.gtt_trailing = true;
    state.trailing_points = "2.00".into();
    let confirm = build_confirm(&state, Some(1523.40), 0).unwrap();
    assert!(matches!(confirm.action, PendingAction::PlaceGtt { .. }));
    let (kind, condition, _) = gtt_wire_form(&confirm.action);
    assert_eq!(kind, "trailing-two-leg");
    assert_eq!(condition["trailing_points"], serde_json::json!([2.0]));
}

#[test]
fn a_gtt_review_states_the_price_and_the_move_that_fires_it() {
    let last_rows = |state: &TicketState, ltp| {
        let lines = build_confirm(state, Some(ltp), 0).unwrap().lines;
        lines[lines.len() - 2..]
            .iter()
            .map(|(label, value)| format!("{label} {value}"))
            .collect::<Vec<_>>()
    };
    let mut state = gtt_ticket();
    state.side = Side::Sell;
    state.trailing_points = "2.00".into();
    for modify in [None, Some(42)] {
        state.kind = TicketKind::Gtt {
            modify: modify.map(i64::into),
        };
        for (trailing, ltp, rows) in [
            (false, 1523.4, ["LTP 1523.4", "Fires on a fall to 1500"]),
            (false, 1480.0, ["LTP 1480", "Fires on a rise to 1500"]),
            (
                true,
                1523.4,
                ["LTP 1523.4", "Fires on a fall to 1500, trails up by 2"],
            ),
            (
                true,
                1480.0,
                ["LTP 1480", "Note: trigger 1500 is above the LTP"],
            ),
        ] {
            state.gtt_trailing = trailing;
            assert_eq!(last_rows(&state, ltp), rows);
        }
    }
    assert_eq!(
        last_rows(&oco_ticket(), 1523.4),
        ["Target trg 1500 @ 1499 qty 5", "LTP 1523.4"]
    );
}

#[test]
fn a_gtt_trigger_at_the_last_price_is_refused_on_its_own_field() {
    for (state, ltp, field, message) in [
        (
            gtt_ticket(),
            1500.0,
            TicketField::Trigger,
            "trigger cannot equal the LTP (1500)",
        ),
        (
            oco_ticket(),
            1550.0,
            TicketField::Trigger,
            "trigger cannot equal the LTP (1550)",
        ),
        (
            oco_ticket(),
            1500.0,
            TicketField::TargetTrigger,
            "trigger cannot equal the LTP (1500)",
        ),
    ] {
        let issue = build_confirm(&state, Some(ltp), 0).unwrap_err();
        assert_eq!(
            (issue.field, issue.message.as_str()),
            (Some(field), message)
        );
    }
}

#[test]
fn a_gtt_refresh_keeps_both_legs_and_refuses_either_boundary() {
    for (side, trailing) in [(Side::Buy, false), (Side::Sell, false), (Side::Sell, true)] {
        let mut state = oco_ticket();
        if side == Side::Sell {
            state.select(TicketField::Side, ControlIntent::Option(1), NO_SEED);
        }
        state.gtt_trailing = trailing;
        state.trailing_points = "2.00".into();
        let mut review = build_confirm(&state, Some(1523.40), 0).unwrap();
        let (kind, mut condition, orders) = gtt_wire_form(&review.action);
        let PendingAction::PlaceGtt { params } = &mut review.action else {
            panic!("expected a new GTT");
        };
        for latest in [1499.0, 1500.0, 1550.0, 1551.0] {
            assert!(super::refresh_gtt_price(&state, params, Some(latest)).is_err());
        }
        super::refresh_gtt_price(&state, params, Some(1525.0)).unwrap();
        condition["last_price"] = serde_json::json!(1525.0);
        assert_eq!(gtt_wire_form(&review.action), (kind, condition, orders));
    }
}

#[test]
fn gtt_oco_rejects_equal_or_zero_triggers() {
    let mut state = oco_ticket();
    state.trigger2 = "1550.00".into();
    let err = build_confirm(&state, Some(1523.40), 0).unwrap_err().message;
    assert!(err.contains("different"), "unexpected error: {err}");
    let mut state = oco_ticket();
    state.trigger2 = "0".into();
    assert!(build_confirm(&state, Some(1523.40), 0).is_err());
    state.trigger2 = "".into();
    assert!(build_confirm(&state, Some(1523.40), 0).is_err());
}

#[test]
fn gtt_fields_track_oco_and_trailing() {
    use TicketField as F;
    let mut state = gtt_ticket();
    state.side = Side::Buy;
    assert_eq!(
        state.visible_fields(),
        [
            F::Quantity,
            F::Side,
            F::GttType,
            F::Product,
            F::Price,
            F::Trigger
        ]
    );
    state.side = Side::Sell;
    assert_eq!(
        state.visible_fields(),
        [
            F::Quantity,
            F::Side,
            F::GttType,
            F::Product,
            F::Price,
            F::Trigger,
            F::Trailing
        ]
    );
    state.gtt_trailing = true;
    assert!(state.visible_fields().contains(&F::TrailPoints));
    state.gtt_oco = true;
    assert_eq!(
        state.visible_fields(),
        [
            F::Side,
            F::GttType,
            F::Product,
            F::Quantity,
            F::Price,
            F::Trigger,
            F::TargetQuantity,
            F::TargetPrice,
            F::TargetTrigger,
            F::Trailing,
            F::TrailPoints
        ]
    );
    state.exchange = "NFO".into();
    assert!(!state.visible_fields().contains(&F::Product), "NRML only");
    state.exchange = "BSE".into();
    assert!(state.visible_fields().contains(&F::Product));
    state.kind = TicketKind::Gtt {
        modify: Some(1.into()),
    };
    assert!(
        !state.visible_fields().contains(&F::Product),
        "an existing GTT keeps its product"
    );
}

#[test]
fn autoslice_param_only_when_enabled() {
    let mut state = ticket();
    let form = wire_form(&build_confirm(&state, None, 0).unwrap().action);
    assert!(!form.iter().any(|(k, _)| k == "autoslice"));
    state.autoslice = true;
    let form = wire_form(&build_confirm(&state, None, 0).unwrap().action);
    assert_eq!(
        form.iter()
            .find(|(k, _)| k == "autoslice")
            .map(|(_, v)| v.as_str()),
        Some("true")
    );
}

#[test]
fn confirmation_lines_include_ttl_and_iceberg() {
    let mut state = ticket();
    state.qty = "100".into();
    state.order_type = OrderType::Sl;
    state.trigger = "1520.00".into();
    state.validity = 2;
    state.validity_ttl = 5;
    state.variety = 1;
    state.market_protection = true;
    let confirm = build_confirm(&state, Some(1523.40), 0).unwrap();
    assert_eq!(
        confirm.lines,
        [
            ("Symbol", "NSE:INFY"),
            ("Side", "BUY"),
            ("Qty", "100"),
            ("Type", "SL @ 1523.4 trg 1520"),
            ("Product", "CNC"),
            ("Validity", "TTL 15m"),
            ("Iceberg", "2 legs × 50"),
            ("Variety", "ICEBERG"),
        ]
        .map(|(key, value)| (key.to_string(), value.to_string()))
    );
}

#[test]
fn ttl_validities_emit_supported_minutes() {
    for (ttl_index, minutes) in crate::tui::app::TTL_MINUTES.into_iter().enumerate() {
        let mut state = ticket();
        state.validity = 2;
        state.validity_ttl = ttl_index;
        let form = wire_form(&build_confirm(&state, None, 0).unwrap().action);
        let get = |key: &str| {
            form.iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(get("validity"), Some("TTL"));
        assert_eq!(get("validity_ttl"), Some(minutes.to_string().as_str()));
    }

    let form = wire_form(&build_confirm(&ticket(), None, 0).unwrap().action);
    assert_eq!(
        form.iter()
            .find(|(name, _)| name == "validity")
            .map(|(_, value)| value.as_str()),
        Some("DAY")
    );
    assert!(!form.iter().any(|(name, _)| name == "validity_ttl"));
}

#[test]
fn ticket_prefs_normalize_sl_and_sl_m_to_limit_but_keep_market() {
    let mut state = ticket();
    state.order_type = OrderType::Sl; // SL
    state.trigger = "1520.00".into();
    let confirm = build_confirm(&state, None, 0).unwrap();
    let (_, prefs) = confirm.ticket_prefs.expect("place ticket must store prefs");
    assert_eq!(
        prefs.order_type,
        OrderType::Limit,
        "SL must normalize to LIMIT"
    );

    let mut state = ticket();
    state.order_type = OrderType::SlM; // SL-M
    state.trigger = "1520.00".into();
    let confirm = build_confirm(&state, None, 0).unwrap();
    let (_, prefs) = confirm.ticket_prefs.expect("place ticket must store prefs");
    assert_eq!(
        prefs.order_type,
        OrderType::Limit,
        "SL-M must normalize to LIMIT"
    );

    let mut state = ticket();
    state.order_type = OrderType::Market; // MARKET
    let confirm = build_confirm(&state, None, 0).unwrap();
    let (_, prefs) = confirm.ticket_prefs.expect("place ticket must store prefs");
    assert_eq!(
        prefs.order_type,
        OrderType::Market,
        "MARKET must be remembered as-is"
    );

    let state = ticket();
    let confirm = build_confirm(&state, None, 0).unwrap();
    let (_, prefs) = confirm.ticket_prefs.expect("place ticket must store prefs");
    assert_eq!(
        prefs.order_type,
        OrderType::Limit,
        "LIMIT must be remembered as-is"
    );
}

#[test]
fn iceberg_variety_derives_leg_quantity() {
    let mut state = ticket();
    state.variety = 1; // iceberg
    state.iceberg_legs = "3".into();
    state.qty = "99".into();
    let confirm = build_confirm(&state, None, 0).unwrap();
    assert!(matches!(
        confirm.action,
        PendingAction::Place {
            variety: Variety::Iceberg,
            ..
        }
    ));
    let form = wire_form(&confirm.action);
    let get = |key: &str| form.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    assert_eq!(get("iceberg_legs"), Some("3"));
    assert_eq!(get("iceberg_quantity"), Some("33"));
    state.variety = 0;
    let form = wire_form(&build_confirm(&state, None, 0).unwrap().action);
    assert!(!form.iter().any(|(k, _)| k == "iceberg_legs"));
    assert!(!form.iter().any(|(k, _)| k == "iceberg_quantity"));
}

#[test]
fn iceberg_rounds_uneven_split_up_like_kite_web() {
    let mut state = ticket();
    state.variety = 1;
    state.iceberg_legs = "3".into();
    state.qty = "100".into();
    let form = wire_form(&build_confirm(&state, None, 0).unwrap().action);
    let per_leg = form
        .iter()
        .find(|(key, _)| key == "iceberg_quantity")
        .map(|(_, value)| value.as_str());
    assert_eq!(per_leg, Some("34"));
}

#[test]
fn iceberg_splits_are_lot_aligned() {
    let mut state = ticket();
    state.variety = 1;
    state.lot_size = 75;
    state.iceberg_legs = "2".into();
    state.qty = "150".into();
    let form = wire_form(&build_confirm(&state, None, 0).unwrap().action);
    let get = |key: &str| form.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    assert_eq!(get("iceberg_quantity"), Some("75"));
    state.qty = "225".into();
    let form = wire_form(&build_confirm(&state, None, 0).unwrap().action);
    let per_leg = form
        .iter()
        .find(|(key, _)| key == "iceberg_quantity")
        .map(|(_, value)| value.as_str());
    assert_eq!(per_leg, Some("150"));
}

#[test]
fn commodity_exchanges_reject_iceberg_orders() {
    for exchange in ["MCX", "NCO", "BCD"] {
        let mut state = ticket();
        state.exchange = exchange.to_string();
        state.product = 2; // NRML
        state.variety = 1;
        state.qty = "10".into();
        state.iceberg_legs = "2".into();
        let err = build_confirm(&state, None, 0).unwrap_err().message;
        assert_eq!(
            err,
            format!("iceberg orders are not available on {exchange}")
        );
        assert_eq!(super::ticket_varieties(exchange), &["regular"]);
    }
}

#[test]
fn iceberg_rejects_bad_legs() {
    let mut state = ticket();
    state.variety = 1;
    state.qty = "100".into();
    for legs in ["1", "51"] {
        state.iceberg_legs = legs.to_string().into();
        assert_eq!(
            build_confirm(&state, None, 0).unwrap_err().field,
            Some(TicketField::Legs)
        );
    }
}

#[test]
fn fno_iceberg_under_five_lots_quotes_kite_webs_message() {
    let mut state = ticket();
    state.exchange = "NFO".to_string();
    state.product = 2; // NRML
    state.variety = 1;
    state.lot_size = 65;
    state.qty = "65".into();
    state.iceberg_legs = "2".into();
    assert_eq!(
        build_confirm(&state, Some(39.95), 0).unwrap_err().message,
        "F&O Iceberg orders require minimum 5 lots (or 325 order qty.)"
    );
    state.qty = "325".into();
    assert!(build_confirm(&state, Some(39.95), 0).is_ok());

    state.lot_size = 1;
    state.qty = "4".into();
    assert_eq!(
        build_confirm(&state, Some(39.95), 0).unwrap_err().message,
        "F&O Iceberg orders require minimum 5 lots/qty."
    );
}

#[test]
fn equity_iceberg_requires_a_one_lakh_order_value() {
    let mut state = ticket();
    state.variety = 1;
    state.qty = "100".into();
    state.price = "500.00".into();
    assert_eq!(
        build_confirm(&state, Some(500.0), 0).unwrap_err().message,
        "Equity Iceberg orders require minimum 1,00,000 value, set order qty. to atleast 200 \
         (current value: 50000.00)"
    );
    assert_eq!(
        build_confirm(&state, None, 0).unwrap_err().field,
        Some(TicketField::Quantity),
        "the limit price sets the value, so no tick is needed"
    );
    state.qty = "200".into();
    assert!(build_confirm(&state, Some(500.0), 0).is_ok());
    assert!(build_confirm(&state, None, 0).is_ok());

    state.order_type = OrderType::Market;
    let issue = build_confirm(&state, Some(500.0), 0).unwrap_err();
    assert_eq!(issue.field, Some(TicketField::OrderType));
    assert_eq!(issue.message, "iceberg orders support LIMIT or SL orders");
}

#[test]
fn a_bfo_order_cannot_expire_after_some_minutes() {
    let mut state = ticket();
    state.exchange = "BFO".to_string();
    state.product = 2;
    state.validity = 2;
    let issue = build_confirm(&state, Some(500.0), 0).unwrap_err();
    assert_eq!(issue.field, Some(TicketField::Validity));
    assert_eq!(issue.message, "validity TTL is not supported on BFO");
}

#[test]
fn iceberg_leg_count_above_quantity_uses_kite_webs_unit() {
    let mut state = ticket();
    state.variety = 1;
    state.qty = "19".into();
    state.price = "6000.00".into();
    state.iceberg_legs = "20".into();
    assert_eq!(
        build_confirm(&state, Some(6000.0), 0).unwrap_err().message,
        "Order qty. should be greater than Iceberg legs"
    );

    let mut fno = ticket();
    fno.exchange = "NFO".to_string();
    fno.product = 2; // NRML
    fno.variety = 1;
    fno.lot_size = 10;
    fno.qty = "80".into(); // 8 lots, clears the 5-lot floor
    fno.iceberg_legs = "9".into();
    assert_eq!(
        build_confirm(&fno, Some(39.95), 0).unwrap_err().message,
        "Order lots should be greater than Iceberg legs"
    );
}

#[test]
fn gtt_trigger_seeds_the_way_kite_web_does() {
    assert_eq!(
        (gtt_default_trigger_percent("NFO-OPT")).to_bits(),
        10.0_f64.to_bits()
    );
    assert_eq!(
        (gtt_default_trigger_percent("MCX-OPT")).to_bits(),
        10.0_f64.to_bits()
    );
    assert_eq!(
        (gtt_default_trigger_percent("NFO-FUT")).to_bits(),
        2.0_f64.to_bits()
    );
    assert_eq!(
        (gtt_default_trigger_percent("NSE")).to_bits(),
        5.0_f64.to_bits()
    );
    assert_eq!(
        (gtt_default_trigger_percent("")).to_bits(),
        5.0_f64.to_bits()
    );

    assert_eq!(
        gtt_seed_trigger(39.95, 10.0, 0.05).as_deref(),
        Some("43.90")
    );
    assert_eq!(
        gtt_seed_trigger(1000.0, 5.0, 0.05).as_deref(),
        Some("1050.00")
    );
    assert_eq!(
        gtt_seed_trigger(1000.0, -5.0, 0.05).as_deref(),
        Some("950.00")
    );
    assert_eq!(gtt_seed_trigger(0.0, 10.0, 0.05), None);
    assert_eq!(gtt_seed_trigger(0.05, -95.0, 0.05), None);
}

#[test]
fn gtt_trigger_below_the_floor_quotes_kites_message() {
    let mut state = ticket();
    state.kind = TicketKind::Gtt { modify: None };
    state.exchange = "BFO".to_string();
    state.product = 2; // NRML
    state.price = "0.05".into();
    state.trigger = "".into();
    assert_eq!(
        build_confirm(&state, Some(0.05), 0).unwrap_err().message,
        "trigger price is required"
    );
    state.trigger = "0".into();
    assert_eq!(
        build_confirm(&state, Some(0.05), 0).unwrap_err().message,
        "Trigger cannot be created with trigger price less than 0.05"
    );
    state.trigger = "0.05".into();
    assert!(build_confirm(&state, Some(0.10), 0).is_ok());

    state.gtt_oco = true;
    state.qty2 = state.qty.clone();
    state.price2 = "0.10".into();
    state.trigger2 = "".into();
    assert_eq!(
        build_confirm(&state, Some(0.05), 0).unwrap_err().message,
        "second trigger price is required"
    );
}

#[test]
fn visible_fields_track_mode_and_variety() {
    use TicketField as F;
    let mut state = ticket();
    assert_eq!(
        state.visible_fields(),
        [
            F::Quantity,
            F::OrderType,
            F::Price,
            F::Product,
            F::Validity,
            F::Autoslice,
            F::Variety
        ]
    );
    state.variety = 1;
    assert!(state.visible_fields().contains(&F::Legs));
    state.variety = 0;
    state.modify = Some(ModifyTarget {
        parent_order_id: None,
        order_id: "X1".to_string(),
        variety: "regular".to_string(),
        quantity_editable: true,
        seen: SeenOrder::default(),
        order_type: OrderType::Limit,
        product: "CNC".to_string(),
        validity: "DAY".to_string(),
    });
    assert_eq!(
        state.visible_fields(),
        [F::Quantity, F::OrderType, F::Price]
    );
    assert!(!state.variety_is_iceberg());
}

#[test]
fn steps_iceberg_legs_within_range() {
    assert_eq!(step_legs("", 1), "3"); // empty seeds two legs, then +1
    assert_eq!(step_legs("2", -1), "2"); // clamps at the minimum
    assert_eq!(step_legs("50", 1), "50"); // clamps at the maximum
    assert_eq!(step_legs("5", 1), "6");
}

#[test]
fn autoslice_param_forced_above_freeze_and_iceberg_skips() {
    let mut state = ticket();
    state.freeze_quantity = Some(100);
    state.autoslice = false;
    state.qty = "50".into();
    assert!(!state.effective_autoslice());

    state.autoslice = true;
    assert!(state.effective_autoslice());

    state.autoslice = false;
    state.qty = "150".into();
    assert!(state.effective_autoslice());

    state.variety = 1;
    assert!(!state.effective_autoslice());

    let gtt = gtt_ticket();
    assert!(!gtt.effective_autoslice());

    let mut modify = ticket();
    modify.modify = Some(ModifyTarget {
        parent_order_id: None,
        order_id: "X1".to_string(),
        variety: "regular".to_string(),
        quantity_editable: true,
        seen: SeenOrder::default(),
        order_type: OrderType::Limit,
        product: "CNC".to_string(),
        validity: "DAY".to_string(),
    });
    assert!(!modify.effective_autoslice());
}

#[test]
fn sliced_orders_allow_total_quantity_above_exchange_limit() {
    let mut regular = ticket();
    regular.freeze_quantity = Some(100);
    regular.max_order_quantity = Some(100);
    regular.qty = "200".into();
    let form = wire_form(&build_confirm(&regular, None, 0).unwrap().action);
    assert_eq!(
        form.iter()
            .find(|(name, _)| name == "autoslice")
            .map(|(_, value)| value.as_str()),
        Some("true")
    );

    let mut iceberg = ticket();
    iceberg.variety = 1;
    iceberg.freeze_quantity = Some(100);
    iceberg.max_order_quantity = Some(100);
    iceberg.qty = "200".into();
    iceberg.iceberg_legs = "2".into();
    let form = wire_form(&build_confirm(&iceberg, None, 0).unwrap().action);
    assert_eq!(
        form.iter()
            .find(|(name, _)| name == "iceberg_quantity")
            .map(|(_, value)| value.as_str()),
        Some("100")
    );
}

#[test]
fn max_order_quantity_rejected_regular_and_gtt() {
    let mut state = ticket();
    state.max_order_quantity = Some(5);
    state.qty = "10".into();
    let err = build_confirm(&state, None, 0).unwrap_err().message;
    assert!(err.contains("exceeds max order quantity"), "got: {err}");

    state.qty = "5".into();
    assert!(build_confirm(&state, None, 0).is_ok());

    let mut gtt = gtt_ticket();
    gtt.max_order_quantity = Some(5);
    gtt.qty = "10".into();
    let err = build_confirm(&gtt, Some(100.0), 0).unwrap_err().message;
    assert!(err.contains("exceeds max order quantity"), "got: {err}");

    let mut oco = oco_ticket();
    oco.max_order_quantity = Some(5);
    oco.qty = "10".into();
    let err = build_confirm(&oco, Some(100.0), 0).unwrap_err().message;
    assert!(err.contains("exceeds max order quantity"), "got: {err}");
}

#[test]
fn iceberg_per_leg_rejected_above_freeze() {
    let mut state = ticket();
    state.variety = 1;
    state.iceberg_legs = "2".into();
    state.qty = "200".into();
    state.freeze_quantity = Some(50); // per-leg qty 100 > 50 freeze
    let err = build_confirm(&state, None, 0).unwrap_err().message;
    assert!(
        err.contains("per-leg quantity") && err.contains("exceeds freeze"),
        "got: {err}"
    );

    state.freeze_quantity = Some(200);
    assert!(build_confirm(&state, None, 0).is_ok());
}

#[test]
fn edit_numeric_rejects_second_dot() {
    let mut buffer = TextInput::default();
    for ch in "12.3.4".chars() {
        edit_numeric(&mut buffer, KeyCode::Char(ch).into());
    }
    assert_eq!(buffer, "12.34");
    edit_numeric(&mut buffer, KeyCode::Backspace.into());
    assert_eq!(buffer, "12.3");
    edit_numeric(&mut buffer, KeyCode::Backspace.into()); // "12."
    edit_numeric(&mut buffer, KeyCode::Backspace.into()); // "12"
    edit_numeric(&mut buffer, KeyCode::Char('.').into());
    assert_eq!(buffer, "12.");
}

#[test]
fn signed_numeric_accepts_only_a_leading_minus() {
    let mut buffer = TextInput::default();
    for code in [
        KeyCode::Char('-'),
        KeyCode::Char('3'),
        KeyCode::Char('.'),
        KeyCode::Char('5'),
        KeyCode::Char('-'),
    ] {
        edit_signed_numeric(&mut buffer, code.into());
    }
    assert_eq!(buffer, "-3.5");
}

fn type_str(buffer: &mut TextInput, s: &str) {
    for ch in s.chars() {
        super::edit_quantity(buffer, KeyCode::Char(ch).into());
    }
}

#[test]
fn edit_quantity_rejects_dot() {
    let mut buffer = TextInput::default();
    type_str(&mut buffer, "12");
    super::edit_quantity(&mut buffer, KeyCode::Char('.').into());
    assert_eq!(buffer, "12");
}

#[test]
fn edit_quantity_collapses_leading_zeros() {
    let mut buffer = TextInput::default();
    type_str(&mut buffer, "007");
    assert_eq!(buffer, "7");
    let mut buffer = TextInput::default();
    type_str(&mut buffer, "0");
    assert_eq!(buffer, "0");
}

#[test]
fn edit_quantity_backspace_deletes() {
    let mut buffer = TextInput::default();
    type_str(&mut buffer, "123");
    super::edit_quantity(&mut buffer, KeyCode::Backspace.into());
    assert_eq!(buffer, "12");
}

#[test]
fn edit_quantity_caps_at_ten_digits_and_u32_max() {
    let mut buffer = TextInput::default();
    type_str(&mut buffer, "99999999999999"); // far more than 10 digits typed
    assert!(
        buffer.chars().count() <= 10,
        "buffer grew past 10 digits: {buffer:?}"
    );
    assert!(
        buffer.parse::<u32>().is_ok(),
        "buffer must stay a valid u32: {buffer:?}"
    );

    let mut buffer = TextInput::from("4294967295");
    super::edit_quantity(&mut buffer, KeyCode::Char('1').into());
    assert_eq!(buffer, "4294967295");
}

#[test]
fn edit_legs_is_digits_only_and_capped_at_two_chars() {
    let mut buffer = TextInput::default();
    super::edit_legs(&mut buffer, KeyCode::Char('.').into());
    assert_eq!(buffer, "", "a dot must never be accepted");
    super::edit_legs(&mut buffer, KeyCode::Char('5').into());
    super::edit_legs(&mut buffer, KeyCode::Char('0').into());
    assert_eq!(buffer, "50");
    super::edit_legs(&mut buffer, KeyCode::Char('9').into());
    assert_eq!(buffer, "50");
    super::edit_legs(&mut buffer, KeyCode::Backspace.into());
    assert_eq!(buffer, "5");
}

#[test]
fn a_number_is_edited_at_the_cursor() {
    use KeyCode::{Backspace, Char, Delete, End, Home, Left, Right};
    let quantity: super::NumberEdit = super::edit_quantity;
    let price: super::NumberEdit = edit_numeric;
    let level: super::NumberEdit = edit_signed_numeric;
    let legs: super::NumberEdit = super::edit_legs;
    for (edit, before, keys, after) in [
        (quantity, "1050", &[Home, Delete][..], "050"),
        (quantity, "1050", &[Home, Delete, Char('2')], "2050"),
        (
            quantity,
            "1000",
            &[Home, Delete, Char('0'), Char('2')],
            "2000",
        ),
        (quantity, "50", &[Home, Char('0'), Char('1')], "150"),
        (quantity, "150", &[Home, Right, Char('.')], "150"),
        (quantity, "4294967295", &[Home, Char('1')], "4294967295"),
        (
            quantity,
            "4294967295",
            &[Home, Delete, Char('1')],
            "1294967295",
        ),
        (quantity, "10", &[Left, Backspace, Backspace], "0"),
        (price, "1500.00", &[Home, Right, Char('.')], "1500.00"),
        (
            price,
            "1500.00",
            &[Left, Left, Left, Delete, Char('.')],
            "1500.00",
        ),
        (price, "1500.00", &[Home, End, Left, Char('5')], "1500.050"),
        (level, "3.5", &[Home, Char('-')], "-3.5"),
        (level, "3.5", &[Left, Char('-')], "3.5"),
        (level, "-3.5", &[Home, Char('1')], "-3.5"),
        (level, "-3.5", &[Home, Char('-')], "-3.5"),
        (level, "-3.5", &[Home, Delete], "3.5"),
        (legs, "12", &[Home, Char('3')], "12"),
        (legs, "12", &[Home, Delete, Char('3')], "32"),
    ] {
        let mut input = TextInput::from(before);
        for key in keys {
            let text = input.to_string();
            assert_eq!(
                edit(&mut input, (*key).into()),
                *input != *text,
                "{before} {keys:?}"
            );
        }
        assert_eq!(input, after, "{before} {keys:?}");
    }
}

#[test]
fn step_qty_overflowed_buffer_is_clamped_not_reset() {
    let huge = "99999999999999"; // all digits, overflows u32::MAX
    assert_eq!(step_qty(huge, 10, 1), u32::MAX.to_string());
    assert_eq!(step_qty(huge, 10, -1), (u32::MAX - 10).to_string());
}

proptest! {
    #[test]
    fn edit_quantity_property_never_exceeds_bounds(keys in prop::collection::vec(prop::sample::select(vec!['0','1','2','3','4','5','6','7','8','9','.','\u{8}']), 0..40)) {
        let mut buffer = TextInput::default();
        for ch in keys {
            let code = if ch == '\u{8}' { KeyCode::Backspace } else { KeyCode::Char(ch) };
            super::edit_quantity(&mut buffer, code.into());
            prop_assert!(buffer.chars().all(|c| c.is_ascii_digit()));
            prop_assert!(buffer.chars().count() <= 10);
            prop_assert!(buffer.is_empty() || buffer.parse::<u32>().is_ok());
        }
    }
}
const NO_SEED: super::GttSeed = super::GttSeed {
    ltp: None,
    percent: 5.0,
};

#[test]
fn an_exact_mouse_choice_and_a_keyboard_walk_agree() {
    let mut walked = ticket();
    walked.order_type = OrderType::Market;
    for _ in 0..3 {
        walked.select(TicketField::OrderType, ControlIntent::Next, NO_SEED);
    }
    let mut clicked = ticket();
    clicked.order_type = OrderType::Market;
    clicked.select(TicketField::OrderType, ControlIntent::Option(3), NO_SEED);
    assert_eq!(walked.order_type, clicked.order_type);
    assert_eq!(walked.price, clicked.price);
    assert_eq!(walked.trigger, clicked.trigger);
    assert_eq!(
        build_confirm(&walked, None, 0).unwrap_err().message,
        build_confirm(&clicked, None, 0).unwrap_err().message
    );
}

#[test]
fn switching_to_market_or_sl_m_turns_market_protection_on() {
    let sends_protection = |state: &TicketState| {
        wire_form(&build_confirm(state, None, 0).unwrap().action)
            .contains(&("market_protection".to_string(), "-1".to_string()))
    };
    let mut state = ticket();
    state.select(TicketField::OrderType, ControlIntent::Option(0), NO_SEED);
    assert_eq!(state.order_type, OrderType::Market);
    assert!(state.market_protection);
    assert!(sends_protection(&state));

    // Re-selecting MARKET keeps the closing-auction choice.
    state.select(TicketField::Protection, ControlIntent::Option(0), NO_SEED);
    assert!(!state.market_protection);
    state.select(TicketField::OrderType, ControlIntent::Option(0), NO_SEED);
    assert!(!state.market_protection);
    assert!(!sends_protection(&state));

    state.select(TicketField::OrderType, ControlIntent::Option(1), NO_SEED);
    assert!(!state.market_protection, "LIMIT carries no protection");
    state.trigger = "1500.00".into();
    state.select(TicketField::OrderType, ControlIntent::Option(3), NO_SEED);
    assert_eq!(state.order_type, OrderType::SlM);
    assert!(state.market_protection);
    assert!(sends_protection(&state));
}

#[test]
fn closing_auction_is_the_only_market_ticket_without_protection() {
    for (exchange, kind, variety, closing_auction) in [
        ("NSE", OrderType::Market, 0, true),
        ("BSE", OrderType::Market, 0, true),
        ("NFO", OrderType::Market, 0, false),
        ("NSE", OrderType::SlM, 0, false),
        ("NSE", OrderType::Market, 2, false),
    ] {
        let mut state = ticket();
        state.exchange = exchange.into();
        state.variety = variety;
        if exchange == "NFO" {
            state.product = 2; // NRML
        }
        if variety == 2 {
            state.product = 1; // MIS
        }
        let order_type = if kind == OrderType::SlM { 3 } else { 0 };
        state.select(
            TicketField::OrderType,
            ControlIntent::Option(order_type),
            NO_SEED,
        );
        state.trigger = "1500.00".into();
        state.select(TicketField::Protection, ControlIntent::Option(0), NO_SEED);
        let review = build_confirm(&state, None, 0).unwrap();
        let form = wire_form(&review.action);
        let value = form.iter().find(|(key, _)| key == "market_protection");
        assert_eq!(
            value.map(|(_, value)| value.as_str()),
            if closing_auction { None } else { Some("-1") },
            "{exchange} {kind} variety {variety}"
        );
        if closing_auction {
            assert!(
                review
                    .lines
                    .iter()
                    .any(|(key, value)| key == "Protection" && value.contains("closing auction"))
            );
        }
    }
}

#[test]
fn clicking_the_selected_option_changes_nothing() {
    let mut state = ticket();
    state.order_type = OrderType::Limit; // LIMIT
    state.price = "1523.40".into();
    state.select(TicketField::OrderType, ControlIntent::Option(1), NO_SEED);
    assert_eq!(state.order_type, OrderType::Limit);
    assert_eq!(
        state.price, "1523.40",
        "re-selecting LIMIT must not clear its own price"
    );
    assert_eq!(state.focused(), TicketField::OrderType);
}

#[path = "regressions.rs"]
mod regressions;

#[test]
fn a_new_oco_seeds_the_stop_loss_on_the_side_kite_expects() {
    let seed = super::GttSeed {
        ltp: Some(1000.0),
        percent: 10.0,
    };
    for (side, stoploss, target) in [(Side::Sell, 900.0, 1100.0), (Side::Buy, 1100.0, 900.0)] {
        let mut state = gtt_ticket();
        state.side = side;
        state.trigger = "".into();
        state.gtt_price_is_default = true;
        state.select(TicketField::GttType, ControlIntent::Option(1), seed);
        let parsed = |raw: &str| raw.parse::<f64>().unwrap();
        assert_eq!(
            (parsed(&state.trigger), parsed(&state.trigger2)),
            (stoploss, target),
            "{side:?}"
        );
    }
}

#[test]
fn switching_an_oco_side_moves_the_legs_with_it() {
    let mut state = oco_ticket();
    state.select(TicketField::Side, ControlIntent::Option(1), NO_SEED);
    assert_eq!(state.side, Side::Sell);
    assert_eq!(
        (&*state.trigger, &*state.price, &*state.qty),
        ("1500.00", "1499.00", "5")
    );
    assert_eq!(
        (&*state.trigger2, &*state.price2, &*state.qty2),
        ("1550.00", "1551.00", "10")
    );
    let confirm = build_confirm(&state, Some(1523.40), 0).unwrap();
    assert!(matches!(confirm.action, PendingAction::PlaceGtt { .. }));
    let (_, _, orders) = gtt_wire_form(&confirm.action);
    assert_eq!(
        (orders[0]["price"].as_f64(), orders[0]["quantity"].as_u64()),
        (Some(1499.0), Some(5))
    );
    assert_eq!(
        (orders[1]["price"].as_f64(), orders[1]["quantity"].as_u64()),
        (Some(1551.0), Some(10))
    );
    state.select(TicketField::Side, ControlIntent::Option(0), NO_SEED);
    assert_eq!(state.side, Side::Buy);
    assert_eq!(
        (&*state.trigger, &*state.price, &*state.qty),
        ("1550.00", "1551.00", "10")
    );
    assert_eq!(
        (&*state.trigger2, &*state.price2, &*state.qty2),
        ("1500.00", "1499.00", "5")
    );
}

#[test]
fn an_oco_stop_loss_on_the_wrong_side_of_the_target_is_refused() {
    let mut state = oco_ticket();
    state.side = Side::Sell;
    let issue = build_confirm(&state, Some(1523.40), 0).unwrap_err();
    assert_eq!(issue.field, Some(TicketField::Trigger));
    assert_eq!(
        issue.message,
        "SELL OCO stop loss trigger must be below the target trigger"
    );
}

#[test]
fn an_sl_ticket_refuses_a_trigger_past_its_price() {
    for (side, trigger, message) in [
        (
            Side::Buy,
            "1510.00",
            "trigger price cannot be higher than the price of a BUY SL order",
        ),
        (
            Side::Sell,
            "1490.00",
            "trigger price cannot be lower than the price of a SELL SL order",
        ),
    ] {
        let mut state = ticket();
        state.side = side;
        state.order_type = OrderType::Sl;
        state.price = "1500.00".into();
        state.trigger = trigger.into();
        let issue = build_confirm(&state, Some(1505.0), 0).unwrap_err();
        assert_eq!(issue.field, Some(TicketField::Trigger), "{side:?}");
        assert_eq!(issue.message, message, "{side:?}");

        state.trigger = "1500.00".into();
        assert!(
            build_confirm(&state, Some(1505.0), 0).is_ok(),
            "{side:?}: a trigger at the price is accepted"
        );
    }
}

#[test]
fn a_modify_into_sl_refuses_a_trigger_past_its_price() {
    let mut state = ticket();
    state.side = Side::Sell;
    state.modify = Some(ModifyTarget {
        parent_order_id: None,
        order_id: "1".into(),
        variety: "regular".into(),
        quantity_editable: true,
        seen: SeenOrder::default(),
        order_type: OrderType::Limit,
        product: "CNC".into(),
        validity: "DAY".into(),
    });
    state.order_type = OrderType::Sl;
    state.price = "1500.00".into();
    state.trigger = "1490.00".into();
    let issue = build_confirm(&state, None, 0).unwrap_err();
    assert_eq!(issue.field, Some(TicketField::Trigger));
    assert_eq!(
        issue.message,
        "trigger price cannot be lower than the price of a SELL SL order"
    );
}

#[test]
fn a_pasted_number_goes_in_whole_or_not_at_all() {
    use super::{NumberEdit, edit_legs, edit_numeric, edit_quantity, pasted_number};
    let quantity: NumberEdit = edit_quantity;
    let price: NumberEdit = edit_numeric;
    let level: NumberEdit = edit_signed_numeric;
    let legs: NumberEdit = edit_legs;
    for (edit, text, number) in [
        (quantity, "1,000", "1000"),
        (quantity, " 1,00,000\r\n", "100000"),
        (quantity, "007", "007"),
        (price, "₹1,234.50", "1234.50"),
        (price, "Rs. 1,234.50", "1234.50"),
        (price, "Rs.50", "50"),
        (price, "Rs 0.50", "0.50"),
        (quantity, "+10", "10"),
        (price, ".5", ".5"),
        (level, "-1,250.5", "-1250.5"),
        (legs, "10", "10"),
    ] {
        assert_eq!(
            pasted_number(edit, text).as_deref(),
            Some(number),
            "{text:?}"
        );
    }
    for (edit, text) in [
        (quantity, "10.00"),
        (quantity, "10.5"),
        (quantity, "10 @ 1520.50"),
        (quantity, "10\t20"),
        (quantity, "10\n20"),
        (quantity, "-10"),
        (quantity, "99999999999"),
        (quantity, ""),
        (price, "100-105"),
        (price, "1e3"),
        (price, "1.234,50"),
        (price, "1,5"),
        (price, "1,23,45"),
        (price, "."),
        (price, "1.2.3"),
        (price, "-5"),
        (legs, "100"),
    ] {
        assert_eq!(pasted_number(edit, text), None, "{text:?}");
    }
}
