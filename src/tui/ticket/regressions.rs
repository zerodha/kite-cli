use super::*;
use crate::tui::text_input::TextInput;
use crate::tui::ticket::GttSeed;

#[test]
fn switching_order_type_preserves_hidden_price_and_trigger() {
    let mut state = ticket();
    state.order_type = OrderType::Sl; // SL
    state.trigger = "1500.00".into();
    state.market_protection = true;
    state.select(TicketField::OrderType, ControlIntent::Option(0), NO_SEED);
    assert_eq!(state.price, "1523.40");
    assert_eq!(state.trigger, "1500.00");
    assert_eq!(state.qty, "10", "quantity is untouched by an order type");
    assert!(state.market_protection_enabled());
}

#[test]
fn a_mode_change_that_hides_the_focus_leaves_it_on_the_controlling_row() {
    let mut state = ticket();
    state.focus = TicketField::Price;
    state.select(TicketField::OrderType, ControlIntent::Option(0), NO_SEED);
    assert_eq!(
        state.focused(),
        TicketField::OrderType,
        "MARKET has no price row to stay on"
    );
}

#[test]
fn a_field_issue_survives_tab_and_clears_on_a_relevant_edit() {
    let mut state = ticket();
    state.qty = "0".into();
    let issue = build_confirm(&state, None, 0).unwrap_err();
    assert_eq!(issue.field, Some(TicketField::Quantity));
    state.issue = Some(issue);
    state.move_focus(1);
    assert!(state.issue.is_some(), "Tab alone does not clear a failure");
    state.edit(TicketField::Price, KeyCode::Char('1').into());
    assert!(
        state.issue.is_some(),
        "another field's edit does not clear it either"
    );
    state.edit(TicketField::Quantity, KeyCode::Char('5').into());
    assert!(state.issue.is_none());
}

#[test]
fn a_controlling_row_clears_the_failure_it_makes_moot() {
    let mut state = ticket();
    state.order_type = OrderType::Sl; // SL, which needs a trigger
    state.trigger = "".into();
    let issue = build_confirm(&state, None, 0).unwrap_err();
    assert_eq!(issue.field, Some(TicketField::Trigger));
    state.issue = Some(issue);
    state.select(TicketField::OrderType, ControlIntent::Option(1), NO_SEED);
    assert!(state.issue.is_none());
}

#[test]
fn every_validator_names_the_row_that_failed() {
    use TicketField as F;
    let cases: Vec<(TicketState, F)> = vec![
        (
            TicketState {
                qty: "0".into(),
                ..ticket()
            },
            F::Quantity,
        ),
        (
            TicketState {
                price: "1523.43".into(),
                ..ticket()
            },
            F::Price,
        ),
        (
            TicketState {
                order_type: OrderType::Sl, // SL
                trigger: "0".into(),
                ..ticket()
            },
            F::Trigger,
        ),
        (
            TicketState {
                variety: 1, // iceberg
                iceberg_legs: "99".into(),
                qty: "100".into(),
                ..ticket()
            },
            F::Legs,
        ),
        (
            TicketState {
                exchange: "NFO".to_string(),
                product: 3, // MTF, which F&O never accepts
                ..ticket()
            },
            F::Product,
        ),
    ];
    for (state, field) in cases {
        let issue = build_confirm(&state, Some(1500.0), 0).unwrap_err();
        assert_eq!(issue.field, Some(field), "{}", issue.message);
    }
    let mut oco = oco_ticket();
    oco.trigger2 = oco.trigger.clone();
    oco.price2 = oco.price.clone();
    let issue = build_confirm(&oco, Some(1523.40), 0).unwrap_err();
    assert_eq!(issue.field, Some(F::TargetTrigger));
}

#[test]
fn a_conversion_bucket_change_reseeds_the_quantity_but_a_reselect_does_not() {
    let mut state = PositionConversionState::new(&conversion_position(), 1)
        .expect("the fixture has convertible buckets");
    let first = state.qty.clone();
    state.select(ConversionField::Quantity, ControlIntent::Focus);
    state.qty = "3".into();
    state.select(ConversionField::Bucket, ControlIntent::Option(0));
    assert_eq!(state.qty, "3");
    state.select(ConversionField::Bucket, ControlIntent::Next);
    assert_ne!(state.qty, "3");
    state.select(ConversionField::Bucket, ControlIntent::Previous);
    assert_eq!(state.qty, first);
}

#[test]
fn a_conversion_issue_names_its_row_and_clears_on_that_edit() {
    let mut state = PositionConversionState::new(&conversion_position(), 1)
        .expect("the fixture has convertible buckets");
    state.qty = "0".into();
    let issue = build_position_conversion_confirm(&state).unwrap_err();
    assert_eq!(issue.field, Some(ConversionField::Quantity));
    state.issue = Some(issue);
    state.clear_issue(ConversionField::Bucket);
    assert!(state.issue.is_some(), "another row does not clear it");
    state.clear_issue(ConversionField::Quantity);
    assert!(state.issue.is_none());
}

#[test]
fn tab_walks_every_visible_row_in_both_directions() {
    let mut state = ticket();
    let fields = state.visible_fields();
    let mut seen = Vec::new();
    for _ in 0..fields.len() {
        seen.push(state.focused());
        state.move_focus(1);
    }
    assert_eq!(seen, fields, "Tab visits each visible row once, in order");
    assert_eq!(state.focused(), fields[0], "and then wraps");
    state.move_focus(-1);
    assert_eq!(state.focused(), *fields.last().unwrap());
}

#[test]
fn a_long_value_is_stored_whole_however_the_well_shows_it() {
    let mut state = ticket();
    state.qty = "".into();
    for digit in "1234567890".chars() {
        state.edit(TicketField::Quantity, KeyCode::Char(digit).into());
    }
    assert_eq!(
        state.qty, "1234567890",
        "the buffer is not clipped by a well"
    );
}

#[test]
fn buy_trailing_is_not_a_gtt_focus_target() {
    let mut state = gtt_ticket();
    state.side = Side::Sell;
    state.gtt_trailing = true;
    state.select(TicketField::Side, ControlIntent::Option(0), NO_SEED);
    assert_eq!(state.side, Side::Buy);
    assert!(!state.gtt_trailing, "a BUY trigger cannot trail");
    assert!(!state.visible_fields().contains(&TicketField::Trailing));
}

#[test]
fn a_cover_leg_modify_keeps_its_parent_id_in_the_wire_request() {
    let mut state = ticket();
    state.modify = Some(ModifyTarget {
        parent_order_id: Some("parent".into()),
        order_id: "child".into(),
        variety: "co".into(),
        quantity_editable: false,
        seen: SeenOrder::default(),
        order_type: OrderType::Limit,
        product: "CNC".to_string(),
        validity: "DAY".to_string(),
    });
    let review = build_confirm(&state, None, 1).unwrap();
    let form = wire_form(&review.action);
    assert!(form.contains(&("parent_order_id".into(), "parent".into())));
}

/// Without a price there is no suggestion yet, so the swapped limit is the trader's.
#[test]
fn a_target_limit_moved_by_a_side_change_is_not_replaced() {
    let seed = |ltp| GttSeed { ltp, percent: 5.0 };
    let mut state = gtt_ticket();
    state.side = Side::Buy;
    state.price = "".into();
    state.trigger = "".into();
    state.gtt_price_is_default = true;
    state.select(TicketField::GttType, ControlIntent::Option(1), seed(None));
    state.price2 = "97.00".into();
    state.select(TicketField::Side, ControlIntent::Option(1), seed(None));
    assert_eq!(state.price, "97.00");
    state.select(TicketField::GttType, ControlIntent::Option(0), seed(None));
    state.select(
        TicketField::GttType,
        ControlIntent::Option(1),
        seed(Some(100.0)),
    );
    assert_eq!(state.price, "97.00");
    assert_eq!(state.trigger, "", "a suggested 95 could not sell at 97");
}

/// The trigger, limit and quantity of the first and the second leg.
fn legs(state: &TicketState) -> [[&str; 3]; 2] {
    [
        [&state.trigger, &state.price, &state.qty],
        [&state.trigger2, &state.price2, &state.qty2],
    ]
}

#[test]
fn a_single_gtt_keeps_its_leg_through_oco_and_back() {
    let seed = GttSeed {
        ltp: Some(1500.0),
        percent: 5.0,
    };
    let above = ["1650.00", "1645.00", "20"];
    let below = ["1400.00", "1395.00", "20"];
    // The stop loss of a SELL is below the LTP, and of a BUY above it.
    for (side, single, oco) in [
        (Side::Sell, above, [["1425.00", "1425.00", "20"], above]),
        (Side::Sell, below, [below, ["1575.00", "1575.00", "20"]]),
        (Side::Buy, above, [above, ["1425.00", "1425.00", "20"]]),
        (Side::Buy, below, [["1575.00", "1575.00", "20"], below]),
    ] {
        let mut state = gtt_ticket();
        state.kind = TicketKind::Gtt {
            modify: Some(501.into()),
        };
        state.side = side;
        [state.trigger, state.price, state.qty] = single.map(TextInput::from);
        for _ in 0..2 {
            state.select(TicketField::GttType, ControlIntent::Next, seed);
            assert_eq!(legs(&state), oco, "{side:?} {single:?}");
            state.select(TicketField::GttType, ControlIntent::Previous, seed);
            assert_eq!(legs(&state)[0], single, "{side:?} {single:?}");
        }
    }
}

#[test]
fn an_oco_leg_left_on_the_wrong_side_is_suggested_again() {
    let seed = GttSeed {
        ltp: Some(1500.0),
        percent: 5.0,
    };
    let mut state = gtt_ticket();
    state.side = Side::Sell;
    [state.trigger, state.price] = ["1650.00", "1645.00"].map(TextInput::from);
    state.select(TicketField::GttType, ControlIntent::Option(1), seed);
    state.trigger = "1450.00".into();
    state.select(TicketField::GttType, ControlIntent::Option(0), seed);
    state.select(TicketField::GttType, ControlIntent::Option(1), seed);
    assert_eq!(state.trigger, "1450.00", "an edited stop loss stays");

    // The single leg moves below the LTP, where the edited stop loss was.
    state.select(TicketField::GttType, ControlIntent::Option(0), seed);
    [state.trigger, state.price] = ["1400.00", "1395.00"].map(TextInput::from);
    state.select(TicketField::GttType, ControlIntent::Option(1), seed);
    assert_eq!(
        legs(&state).map(|[trigger, price, _]| [trigger, price]),
        [["1400.00", "1395.00"], ["1575.00", "1575.00"]]
    );
}

#[test]
fn a_suggested_price_does_not_take_the_cursor_of_its_trigger() {
    let seed = GttSeed {
        ltp: Some(1500.0),
        percent: 5.0,
    };
    let mut state = gtt_ticket();
    state.side = Side::Sell;
    state.trigger = "1450.00".into();
    state.gtt_price_is_default = true;
    state.edit(TicketField::Trigger, KeyCode::Home.into());
    state.select(TicketField::GttType, ControlIntent::Option(1), seed);
    assert_eq!(state.price, "1450.00");
    state.edit(TicketField::Price, KeyCode::Char('5').into());
    assert_eq!(state.price, "1450.005", "typing appends");
}

#[test]
fn a_cleared_quantity_is_not_filled_from_the_other_leg() {
    let seed = GttSeed {
        ltp: Some(1500.0),
        percent: 5.0,
    };
    let mut state = gtt_ticket();
    state.side = Side::Sell;
    [state.trigger, state.price] = ["1650.00", "1645.00"].map(TextInput::from);
    state.select(TicketField::GttType, ControlIntent::Option(1), seed);
    state.qty = "200".into();
    state.select(TicketField::GttType, ControlIntent::Option(0), seed);
    state.qty = TextInput::default();
    for choice in [1, 0] {
        state.select(TicketField::GttType, ControlIntent::Option(choice), seed);
        assert!(build_confirm(&state, Some(1500.0), 0).is_err());
    }
    assert_eq!(state.qty, "");
}

type Clear = fn(&mut TicketState) -> &mut TextInput;

#[test]
fn a_cleared_trigger_or_limit_stays_empty_through_single_and_back() {
    let seed = |ltp| GttSeed {
        ltp: Some(ltp),
        percent: 5.0,
    };
    let saved = || {
        let mut state = gtt_ticket();
        state.kind = TicketKind::Gtt {
            modify: Some(501.into()),
        };
        state.side = Side::Sell;
        state.gtt_oco = true;
        [state.trigger, state.price, state.qty] = ["1000.00", "995.00", "100"].map(TextInput::from);
        [state.trigger2, state.price2, state.qty2] =
            ["1150.00", "1155.00", "50"].map(TextInput::from);
        state
    };
    let single: [Clear; 2] = [|state| &mut state.trigger, |state| &mut state.price];
    let other: [Clear; 2] = [|state| &mut state.trigger2, |state| &mut state.price2];
    for ltp in [1020.0, 1100.0] {
        for clear in single {
            let mut state = saved();
            state.select(TicketField::GttType, ControlIntent::Option(0), seed(ltp));
            *clear(&mut state) = TextInput::default();
            state.select(TicketField::GttType, ControlIntent::Option(1), seed(ltp));
            assert_eq!(*clear(&mut state), "");
            assert!(build_confirm(&state, Some(ltp), 0).is_err());
        }
        for clear in other {
            let mut state = saved();
            *clear(&mut state) = TextInput::default();
            for choice in [1, 0, 1] {
                let choice = ControlIntent::Option(choice);
                state.select(TicketField::GttType, choice, seed(ltp));
            }
            assert_eq!(*clear(&mut state), "");
            assert!(build_confirm(&state, Some(ltp), 0).is_err());
        }
    }
}

#[test]
fn an_oco_whose_legs_are_on_one_side_of_the_ltp_is_refused() {
    for (side, ltp, field, message) in [
        (
            Side::Buy,
            1600.0,
            TicketField::Trigger,
            "BUY OCO stop loss trigger must be above the LTP (1600)",
        ),
        (
            Side::Buy,
            1400.0,
            TicketField::TargetTrigger,
            "BUY OCO target trigger must be below the LTP (1400)",
        ),
        (
            Side::Sell,
            1400.0,
            TicketField::Trigger,
            "SELL OCO stop loss trigger must be below the LTP (1400)",
        ),
        (
            Side::Sell,
            1600.0,
            TicketField::TargetTrigger,
            "SELL OCO target trigger must be above the LTP (1600)",
        ),
    ] {
        let seed = GttSeed {
            ltp: None,
            percent: 5.0,
        };
        let mut state = oco_ticket();
        if side == Side::Sell {
            state.select(TicketField::Side, ControlIntent::Option(1), seed);
        }
        let issue = build_confirm(&state, Some(ltp), 0).unwrap_err();
        assert_eq!(
            (issue.field, issue.message.as_str()),
            (Some(field), message)
        );
    }
}

fn pick(state: &mut TicketState, field: TicketField, intent: ControlIntent) {
    let seed = GttSeed {
        ltp: None,
        percent: 0.0,
    };
    state.select(field, intent, seed);
}

#[test]
fn leaving_a_cover_order_brings_back_the_order_it_replaced() {
    use ControlIntent::{Next, Previous};
    let sent = |state: &TicketState| wire_form(&build_confirm(state, None, 0).unwrap().action);
    for (order_type, product, validity) in [
        (OrderType::Sl, "CNC", 0),
        (OrderType::SlM, "CNC", 1),
        (OrderType::Limit, "CNC", 2),
        (OrderType::Limit, "MTF", 0),
        (OrderType::Market, "MIS", 0),
    ] {
        let mut state = ticket();
        state.side = Side::Sell;
        state.order_type = order_type;
        state.price = "98.00".into();
        state.trigger = "99.00".into();
        state.product = product_label_index(product);
        state.validity = validity;
        state.autoslice = validity == 0;
        let before = sent(&state);

        // To `co` and back, one way round the list and then the other.
        for steps in [[Previous, Next, Next], [Next, Next, Next]] {
            for step in steps {
                pick(&mut state, TicketField::Variety, step);
            }
            if state.variety != 0 {
                pick(&mut state, TicketField::Variety, Previous);
            }
            assert_eq!(state.variety, 0);
            assert_eq!(sent(&state), before, "{order_type} {product}");
        }

        pick(&mut state, TicketField::Variety, Previous);
        assert!(state.variety_is_co());
        state.trigger = "99.50".into();
        state.price = "98.50".into();
        let cover = sent(&state);
        for (key, value) in [("product", "MIS"), ("trigger_price", "99.5")] {
            let pair = (key.to_string(), value.to_string());
            assert!(cover.contains(&pair), "{cover:?}");
        }
        pick(&mut state, TicketField::Variety, Next);
        assert_eq!(state.trigger, "99.00", "the cover's stop loss is not kept");
        assert_eq!(state.price, "98.50", "a typed price is kept");
        assert_eq!(state.order_type, order_type);
    }
}

#[test]
fn an_order_type_picked_in_a_cover_order_is_kept() {
    let mut state = ticket();
    state.order_type = OrderType::Sl;
    state.trigger = "99.00".into();
    state.product = product_label_index("CNC");
    pick(&mut state, TicketField::Variety, ControlIntent::Previous);
    pick(&mut state, TicketField::OrderType, ControlIntent::Option(0));
    pick(&mut state, TicketField::Variety, ControlIntent::Next);
    assert_eq!(state.order_type, OrderType::Market);
    assert!(state.market_protection);
    assert_eq!(crate::tui::app::PRODUCTS[state.product], "CNC");
    let form = wire_form(&build_confirm(&state, None, 0).unwrap().action);
    assert!(form.iter().all(|(key, _)| key != "trigger_price"));

    // `LIMIT` is where the cover order started, but here it was picked.
    let mut state = ticket();
    state.order_type = OrderType::Sl;
    pick(&mut state, TicketField::Variety, ControlIntent::Previous);
    pick(&mut state, TicketField::OrderType, ControlIntent::Next);
    pick(&mut state, TicketField::OrderType, ControlIntent::Previous);
    assert_eq!(state.order_type, OrderType::Limit);
    pick(&mut state, TicketField::Variety, ControlIntent::Next);
    assert_eq!(state.order_type, OrderType::Limit);
}
