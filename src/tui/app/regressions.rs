use super::navigation::tests::stocked;
use super::test_support::{
    H, W, ato_alert, char_key, char_key_code, click, edit_ticket, listed_app, ltp_tick,
    master_inst, mock_app, open_and_review, open_ticket_state, position, region_of, render, screen,
    server_alert, test_app, ticket_app,
};
use super::{
    AlertFormFocus, AlertFormStage, App, AtoItemFocus, Modal, OrderDetailState, SearchPurpose,
    SearchState, Side, ToastLevel, ui,
};
use crate::tui::candles::SeriesKey;
use crate::tui::data::{AlertListSequence, DataEvent, Order, OrderHistoryRequest};
use crate::tui::event::AppEvent;
use crate::tui::instruments::InstrumentStore;
use crate::tui::text_input::TextInput;
use crate::tui::ticket::{ConversionField, PendingAction, PositionConversionState, TicketField};
use crate::tui::workspace::PaneId;
use crate::tui::workspace::Preset;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use kiteconnect::AlertStatus;
use std::sync::Arc;

#[test]
fn paste_into_search_cannot_execute_a_second_line() {
    let mut app = test_app();
    app.modals.push(Modal::Search(SearchState::default()));
    app.on_event(AppEvent::Paste("INFY\r\nq\n\u{1b}".into()));
    let Some(Modal::Search(search)) = app.modals.last() else {
        panic!("search closed")
    };
    assert_eq!(search.input, "INFY");
    assert!(!app.should_quit);
    app.on_key(KeyEvent::new(
        KeyCode::Char('€'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    ));
    app.on_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::CONTROL));
    let Some(Modal::Search(search)) = app.modals.last() else {
        panic!("search closed")
    };
    assert_eq!(search.input, "INFY");
    app.on_key(char_key_code(KeyCode::Enter));
    assert!(
        matches!(app.modals.last(), Some(Modal::Search(_))),
        "missing master must retain search"
    );
}

#[tokio::test]
async fn a_pasted_number_never_becomes_another_number() {
    fn field(app: &mut App) -> &mut TextInput {
        match app.modals.last_mut() {
            Some(Modal::Ticket(state)) => state.focused_number().expect("a number field").0,
            Some(Modal::PositionConvert(state)) => {
                state.focused_number().expect("a number field").0
            }
            Some(Modal::AtoItem(state)) => state.focused_number().expect("a number field").0,
            Some(Modal::Alert(state)) => &mut state.level,
            other => panic!("expected a form, got {other:?}"),
        }
    }
    let ticket = ticket_app();
    let mut gtt = listed_app();
    gtt.open_gtt_ticket(
        Side::Sell,
        "NSE".into(),
        "INFY".into(),
        1,
        5,
        None,
        None,
        None,
        None,
    );
    let mut convert = test_app();
    let mut net = position("INFY", 1, 10, 0.0, 100.0, 100.0);
    net.day_buy_quantity = 10;
    let mut state = PositionConversionState::new(&net, 1).expect("a day bucket is convertible");
    state.focus = ConversionField::Quantity;
    convert.modals.push(Modal::PositionConvert(Box::new(state)));
    let mut alert = test_app();
    alert.open_alert_edit(&ato_alert());
    if let Some(Modal::Alert(state)) = alert.modals.last_mut() {
        state.focus_field(AlertFormFocus::Level);
    }
    let mut item = test_app();
    item.list_contracts_for_test(&[("NSE", "GOLDBEES", 3_693_569)]);
    item.open_alert_edit(&ato_alert());
    item.open_ato_item_edit();
    if let Some(Modal::AtoItem(state)) = item.modals.last_mut() {
        state.focus = AtoItemFocus::Quantity;
    }
    for (name, mut app) in [
        ("ticket", Box::new(ticket)),
        ("GTT", Box::new(gtt)),
        ("conversion", Box::new(convert)),
        ("alert", Box::new(alert)),
        ("basket order", Box::new(item)),
    ] {
        *field(&mut app) = TextInput::default();
        app.on_event(AppEvent::Paste("12".into()));
        assert_eq!(*field(&mut app), "12", "{name}");
        app.on_event(AppEvent::Paste("10 @ 1520.50".into()));
        assert_eq!(*field(&mut app), "12", "{name}");
        assert!(
            screen(&app, W, H).contains("nothing pasted"),
            "{name} does not say why"
        );
        app.on_key(char_key_code(KeyCode::Home));
        app.on_event(AppEvent::Paste("₹1,000\n".into()));
        assert_eq!(*field(&mut app), "1000", "{name}");
    }
}

fn press(app: &mut App, keys: &[KeyCode]) {
    for key in keys {
        app.on_key(char_key_code(*key));
    }
}

fn reviewed(app: &App) -> &PendingAction {
    match app.modals.last() {
        Some(Modal::Confirm(review)) => &review.action,
        other => panic!("no review: {other:?}"),
    }
}

#[tokio::test]
async fn an_order_is_reviewed_as_edited_in_the_middle_of_its_numbers() {
    use KeyCode::{Backspace, Char, Delete, End, Enter, Home, Left, Right, Tab};
    let mut app = ticket_app();
    edit_ticket(&mut app, |state| {
        state.order_type = kiteconnect::OrderType::Sl;
        state.price = "1500.00".into();
        state.trigger = "1490.00".into();
    });

    press(&mut app, &[Char('0'), Char('0'), Char('0')]);
    assert_eq!(open_ticket_state(&app).qty, "1000", "typing appends");
    press(&mut app, &[Home, Delete, Char('2'), Right, Char('5')]);
    assert_eq!(open_ticket_state(&app).qty, "20500");

    press(&mut app, &[Tab, Tab, Home, Right, Delete, Char('6')]);
    assert_eq!(open_ticket_state(&app).price, "1600.00");
    press(&mut app, &[Tab, Left, Left, Left, Backspace, Char('5')]);
    assert_eq!(open_ticket_state(&app).trigger, "1495.00");
    press(&mut app, &[Home, End, Backspace, Char('5')]);
    assert_eq!(open_ticket_state(&app).trigger, "1495.05");
    assert_eq!(
        open_ticket_state(&app).order_type,
        kiteconnect::OrderType::Sl,
        "a cursor key chose another order type"
    );

    press(&mut app, &[Enter]);
    let sent = crate::tui::ticket::wire_form(reviewed(&app));
    for (field, value) in [
        ("quantity", "20500"),
        ("price", "1600"),
        ("trigger_price", "1495.05"),
    ] {
        assert!(sent.contains(&(field.into(), value.into())), "{sent:?}");
    }
    let shown = screen(&app, W, H);
    assert!(shown.contains("20500"), "{shown}");
    assert!(shown.contains("SL @ 1600 trg 1495.05"), "{shown}");
}

#[tokio::test]
async fn a_gtt_is_reviewed_as_edited_in_the_middle_of_its_numbers() {
    use KeyCode::{Char, Delete, Enter, Home, Left, Right};
    let mut app = listed_app();
    app.on_ws(kiteconnect::ticker::TickerEvent::Connected);
    app.on_ws(kiteconnect::ticker::TickerEvent::Ticks(vec![ltp_tick(
        1, 1500.0,
    )]));
    app.open_gtt_ticket(
        Side::Sell,
        "NSE".into(),
        "INFY".into(),
        1,
        15,
        None,
        None,
        None,
        None,
    );
    edit_ticket(&mut app, |state| {
        state.gtt_oco = true;
        state.gtt_trailing = true;
        state.price = "1400.00".into();
        state.trigger = "1410.00".into();
        state.qty2 = "15".into();
        state.price2 = "1600.00".into();
        state.trigger2 = "1590.00".into();
        state.trailing_points = "2.00".into();
    });
    let replace_second = |digit| [Home, Right, Delete, Char(digit)];
    for (field, digit) in [
        (TicketField::Quantity, '2'),
        (TicketField::Price, '3'),
        (TicketField::Trigger, '3'),
        (TicketField::TargetQuantity, '1'),
        (TicketField::TargetPrice, '7'),
        (TicketField::TargetTrigger, '6'),
    ] {
        edit_ticket(&mut app, |state| state.focus = field);
        press(&mut app, &replace_second(digit));
    }
    edit_ticket(&mut app, |state| state.focus = TicketField::TrailPoints);
    press(&mut app, &[Left, Left, Left, Char('5')]);

    press(&mut app, &[Enter]);
    let (_, condition, orders) = crate::tui::ticket::gtt_wire_form(reviewed(&app));
    assert_eq!(
        condition["trigger_values"],
        serde_json::json!([1310.0, 1690.0])
    );
    assert_eq!(condition["trailing_points"][0], 25.0, "{condition}");
    for (leg, quantity, price) in [(0, 12, 1300.0), (1, 11, 1700.0)] {
        assert_eq!(orders[leg]["quantity"], quantity);
        assert_eq!(orders[leg]["price"], price);
    }
}

#[tokio::test]
async fn a_conversion_is_reviewed_as_edited_in_the_middle_of_its_quantity() {
    use KeyCode::{Char, Enter, Home, Left, Right, Tab};
    let mut app = test_app();
    let mut net = position("INFY", 1, 150, 0.0, 100.0, 100.0);
    net.day_buy_quantity = 150;
    let state = PositionConversionState::new(&net, 1).expect("a day bucket is convertible");
    app.modals.push(Modal::PositionConvert(Box::new(state)));
    press(&mut app, &[Tab, Left, KeyCode::Backspace, Char('2')]);
    press(&mut app, &[Home, Right, KeyCode::Delete, Enter]);
    let PendingAction::ConvertPosition { form } = reviewed(&app) else {
        panic!("not a conversion");
    };
    assert!(form.contains(&("quantity".into(), "10".into())), "{form:?}");
}

#[tokio::test]
async fn an_alert_is_reviewed_as_edited_in_the_middle_of_its_numbers() {
    use KeyCode::{Backspace, Char, Delete, Enter, Home, Left, Right, Tab};
    let mut app = test_app();
    app.list_contracts_for_test(&[("NSE", "GOLDBEES", 3_693_569)]);
    app.open_alert_edit(&ato_alert());
    app.open_ato_item_edit();
    let item = |app: &mut App, change: &dyn Fn(&mut crate::tui::app::AtoItemFormState)| {
        let Some(Modal::AtoItem(state)) = app.modals.last_mut() else {
            panic!("the basket order is not open");
        };
        change(state);
    };
    item(&mut app, &|state| {
        state.order_type = 2; // SL
        state.validity = 2; // TTL
        state.quantity = "15".into();
        state.price = "72.00".into();
        state.trigger = "71.00".into();
        state.ttl = "15".into();
        state.focus = AtoItemFocus::Quantity;
    });
    press(&mut app, &[Home, Right, Delete, Char('2')]);
    item(&mut app, &|state| state.focus = AtoItemFocus::Price);
    press(&mut app, &[Home, Delete, Char('8')]);
    item(&mut app, &|state| state.focus = AtoItemFocus::Trigger);
    press(
        &mut app,
        &[Left, Left, Backspace, Backspace, Char('0'), Char('.')],
    );
    item(&mut app, &|state| state.focus = AtoItemFocus::Ttl);
    press(&mut app, &[Home, Char('1'), Enter]);

    let Some(Modal::Alert(form)) = app.modals.last_mut() else {
        panic!(
            "the order did not go into the basket: {:?}",
            app.modals.last()
        );
    };
    form.level = "1500.00".into();
    form.focus = AlertFormFocus::Level;
    press(&mut app, &[Home, Right, Delete, Char('6'), Tab, Enter]);
    let Some(Modal::Alert(form)) = app.modals.last() else {
        panic!("the alert form closed");
    };
    assert_eq!(form.stage, AlertFormStage::Review, "{:?}", form.issue);
    let sent = form.params(form.level.parse().expect("a level"));
    assert_eq!(sent.rhs_constant.to_string(), "1600");
    let order = form.draft.items()[0].editable().expect("an editable order");
    assert_eq!(order.quantity, 12);
    assert_eq!(order.price.to_string(), "82");
    assert_eq!(order.trigger_price.to_string(), "70");
    assert_eq!(order.validity_ttl, 115);
    let shown = screen(&app, W, H);
    assert!(shown.contains(">= 1600"), "{shown}");
    assert!(
        shown.contains("12 CNC SL 82.00 trigger 70.00 TTL 115"),
        "{shown}"
    );
}

#[test]
fn a_moved_cursor_does_not_keep_the_level_of_another_attribute() {
    let mut app = test_app();
    app.ticks.insert(1, ltp_tick(1, 1520.0));
    app.open_alert_form("NSE", "INFY", 1, "NSE");
    let level = |app: &App| match app.modals.last() {
        Some(Modal::Alert(state)) => state.level.to_string(),
        _ => panic!("the alert form is open"),
    };
    let focus = |app: &mut App, field| match app.modals.last_mut() {
        Some(Modal::Alert(state)) => state.focus = field,
        _ => panic!("the alert form is open"),
    };
    focus(&mut app, AlertFormFocus::Level);
    press(&mut app, &[KeyCode::End]);
    focus(&mut app, AlertFormFocus::Attribute);
    press(&mut app, &[KeyCode::Right]);
    assert_ne!(level(&app), "1520.00", "the level follows the attribute");
    press(&mut app, &[KeyCode::Left]);
    focus(&mut app, AlertFormFocus::Level);
    press(&mut app, &[KeyCode::Char('9')]);
    assert_eq!(level(&app), "9", "a key replaces the new suggestion");
}

#[test]
fn moving_the_cursor_keeps_the_suggested_alert_level() {
    use KeyCode::{Backspace, Char, Delete, Down, End, Home, Left, Right, Up};
    for (keys, level) in [
        (&[Char('9')][..], "9"),
        (&[Char('x')], "1520.00"),
        (&[Home, Delete, Char('2')], "2520.00"),
        (&[Left, Left, Left, Backspace, Char('5')], "1525.00"),
        (&[Home, End, Char('5')], "1520.005"),
        (&[Right, Char('5')], "1520.005"),
        (&[Home, Char('-')], "-1520.00"),
        (&[Home, Right, Char('-')], "1520.00"),
        (&[Home, Up], "1520.05"),
        (&[Home, Down, Backspace], "1519.9"),
    ] {
        let mut app = test_app();
        app.ticks.insert(1, ltp_tick(1, 1520.0));
        app.open_alert_form("NSE", "INFY", 1, "NSE");
        let Some(Modal::Alert(state)) = app.modals.last_mut() else {
            panic!("the alert form is open");
        };
        state.focus = AlertFormFocus::Level;
        press(&mut app, keys);
        assert!(
            matches!(app.modals.last(), Some(Modal::Alert(state)) if state.level == level),
            "{keys:?}: {:?}",
            app.modals.last()
        );
    }
}

#[test]
fn a_pasted_number_replaces_what_the_ticket_suggests() {
    let paste = |app: &mut App, text: &str| app.on_event(AppEvent::Paste(text.into()));
    let mut app = ticket_app();
    edit_ticket(&mut app, |state| state.price = "1500.00".into());

    assert_eq!(open_ticket_state(&app).qty, "1");
    paste(&mut app, "10");
    assert_eq!(open_ticket_state(&app).qty, "10");

    edit_ticket(&mut app, |state| state.focus = TicketField::Price);
    for (pasted, price) in [
        ("1520.50", "1520.50"),
        ("1520", "1520"),
        ("1520 or so", "1520"),
    ] {
        paste(&mut app, pasted);
        assert_eq!(open_ticket_state(&app).price, price, "{pasted}");
    }
}

#[test]
fn a_price_pasted_into_a_gtt_is_no_longer_the_suggested_one() {
    let mut app = listed_app();
    app.open_gtt_ticket(
        Side::Sell,
        "NSE".into(),
        "INFY".into(),
        1,
        5,
        None,
        None,
        None,
        None,
    );
    edit_ticket(&mut app, |state| {
        state.price = "95.00".into();
        state.gtt_price_is_default = true;
        state.focus = TicketField::Price;
    });
    app.on_event(AppEvent::Paste("97.50".into()));
    let state = open_ticket_state(&app);
    assert_eq!(state.price, "97.50");
    assert!(!state.gtt_price_is_default);
}

#[test]
fn pasted_note_keeps_lines_and_expands_tabs_without_quitting() {
    let mut app = test_app();
    app.ephemeral = true;
    app.on_key(char_key('n'));
    app.on_key(char_key('n'));
    app.on_event(AppEvent::Paste("q\r\n\t👩🏽‍💻\u{1b}".into()));
    app.commit_open_editor();
    assert_eq!(app.notes.newest_first()[0].body, "q\n    👩🏽‍💻");
    assert!(!app.should_quit);
}

#[tokio::test]
async fn older_alert_snapshots_cannot_resurrect_deleted_rows() {
    let mut app = test_app();
    let alert = server_alert("INFY", "NSE", ">=", 100.0);
    app.on_data(DataEvent::Alerts {
        sequence: AlertListSequence(1),
        result: Ok(vec![alert.clone()]),
    });
    app.on_data(DataEvent::Alerts {
        sequence: AlertListSequence(3),
        result: Ok(vec![]),
    });
    app.on_data(DataEvent::Alerts {
        sequence: AlertListSequence(2),
        result: Ok(vec![alert]),
    });
    assert!(app.alert_list().is_empty());
    assert_eq!(app.alerts_applied, AlertListSequence(3));
}

#[tokio::test]
async fn enabling_ato_requires_a_rendered_basket_review() {
    let mut app = test_app();
    let mut alert = ato_alert();
    alert.status = AlertStatus::Disabled;
    app.set_alerts(vec![alert]);
    app.show_pane(PaneId::OrdersAlerts);
    app.on_key(char_key('r'));
    let Some(Modal::Confirm(review)) = app.modals.last() else {
        panic!("missing ATO review")
    };
    assert!(matches!(
        review.action,
        PendingAction::SetAlertStatus { .. }
    ));
    assert!(
        review
            .lines
            .iter()
            .any(|(_, order)| order.contains("GOLDBEES"))
    );
    assert!(!app.pending_action);
    app.on_event(AppEvent::Paste("y\n".into()));
    app.on_key(char_key_code(KeyCode::Enter));
    assert!(!app.pending_action, "unseen review cannot send");
    app.on_key(char_key_code(KeyCode::Esc));
    assert!(app.modals.is_empty());
}

#[tokio::test]
async fn changing_an_ato_basket_requires_a_discard_decision() {
    let mut app = test_app();
    app.open_alert_edit(&ato_alert());
    let Some(Modal::Alert(form)) = app.modals.last_mut() else {
        panic!("missing form")
    };
    form.draft.remove(0);
    app.on_key(char_key_code(KeyCode::Esc));
    assert!(
        matches!(app.modals.last(), Some(Modal::Confirm(review)) if matches!(review.action, PendingAction::DiscardAlertDraft))
    );
    app.on_key(char_key('n'));
    assert!(matches!(app.modals.last(), Some(Modal::Alert(form)) if form.draft.is_empty()));
    app.on_key(char_key_code(KeyCode::Esc));
    render(&app, W, H);
    app.on_key(char_key('y'));
    assert!(app.modals.is_empty());
}

#[tokio::test]
async fn an_inflight_alert_status_change_blocks_a_second_toggle() {
    let mut app = test_app();
    let alert = server_alert("INFY", "NSE", ">=", 100.0);
    let uuid = alert.uuid.clone();
    app.set_alerts(vec![alert]);
    app.show_pane(PaneId::OrdersAlerts);
    app.on_key(char_key('r'));
    assert!(app.alert_writes.contains(&uuid));
    app.on_key(char_key('r'));
    assert!(
        app.toasts()
            .iter()
            .any(|toast| toast.text.contains("still loading"))
    );
    app.on_data(DataEvent::AlertStatusSet {
        uuid,
        status: AlertStatus::Disabled,
        confirmed: false,
        result: Ok("INFY".into()),
    });
    assert_eq!(app.alert_list()[0].status, AlertStatus::Disabled);
    assert!(app.alert_writes.is_empty());
}

#[tokio::test]
async fn an_alert_takes_one_change_at_a_time() {
    let mut app = test_app();
    let alert = server_alert("INFY", "NSE", ">=", 100.0);
    let uuid = alert.uuid.clone();
    app.set_alerts(vec![alert]);
    app.show_pane(PaneId::OrdersAlerts);

    // An edit carries the status, so it could enable the alert again.
    app.on_key(char_key('r'));
    app.on_key(char_key('e'));
    assert!(app.modals.is_empty(), "no edit while it is being disabled");
    app.on_data(DataEvent::AlertStatusSet {
        uuid: uuid.clone(),
        status: AlertStatus::Disabled,
        confirmed: false,
        result: Ok("INFY".into()),
    });

    app.on_key(char_key('e'));
    app.on_key(char_key_code(KeyCode::Enter));
    assert!(app.modals.is_empty(), "the edit is sent");
    assert!(app.alert_writes.contains(&uuid));
    app.on_key(char_key('r'));
    let refusals = app.toasts().iter();
    assert_eq!(
        refusals
            .filter(|toast| toast.text.contains("still loading"))
            .count(),
        2,
        "both the edit and the toggle say why"
    );
    app.on_data(DataEvent::AlertModified {
        uuid,
        request: None,
        result: Err("timed out".into()),
    });
    app.on_key(char_key('e'));
    assert!(app.modals.is_empty(), "the change may have been made");
    let read_again = |sequence| DataEvent::Alerts {
        sequence: AlertListSequence(sequence),
        result: Ok(vec![server_alert("INFY", "NSE", ">=", 100.0)]),
    };
    app.on_data(DataEvent::Alerts {
        sequence: AlertListSequence(9),
        result: Err("503".into()),
    });
    app.on_key(char_key('e'));
    assert!(app.modals.is_empty());
    app.on_data(read_again(8));
    app.on_key(char_key('e'));
    assert!(matches!(app.modals.last(), Some(Modal::Alert(_))));
}

#[tokio::test]
async fn an_ato_edited_just_now_is_enabled_only_as_it_is_on_kite() {
    let mut app = test_app();
    let mut alert = ato_alert();
    alert.status = AlertStatus::Disabled;
    app.set_alerts(vec![alert.clone()]);
    app.show_pane(PaneId::OrdersAlerts);
    app.alert_writes.sent(alert.uuid.clone());
    app.on_data(DataEvent::AlertModified {
        uuid: alert.uuid.clone(),
        request: None,
        result: Ok("GOLDBEES".into()),
    });
    app.on_key(char_key('r'));
    assert!(app.modals.is_empty(), "its old orders are not for review");

    let basket = alert.basket.as_mut().unwrap();
    basket.items.push(basket.items[0].clone());
    app.on_data(DataEvent::Alerts {
        sequence: AlertListSequence(9),
        result: Ok(vec![alert]),
    });
    app.on_key(char_key('r'));
    let Some(Modal::Confirm(review)) = app.modals.last() else {
        panic!("the refreshed alert can be reviewed");
    };
    assert!(review.lines.iter().any(|(label, _)| label == "Order 2"));
}

#[tokio::test]
async fn reads_started_before_an_alert_write_cannot_undo_the_status() {
    let mut app = test_app();
    let alert = server_alert("INFY", "NSE", ">=", 100.0);
    let uuid = alert.uuid.clone();
    app.set_alerts(vec![alert.clone()]);
    app.alert_fetch_requests
        .store(4, std::sync::atomic::Ordering::SeqCst);
    app.on_data(DataEvent::AlertStatusSet {
        uuid,
        status: AlertStatus::Disabled,
        confirmed: false,
        result: Ok("INFY".into()),
    });
    app.on_data(DataEvent::Alerts {
        sequence: AlertListSequence(4),
        result: Ok(vec![alert]),
    });
    assert_eq!(app.alert_list()[0].status, AlertStatus::Disabled);
}

#[tokio::test]
async fn an_mtf_only_holding_seeds_its_own_product_and_quantity() {
    use super::test_support::holding;
    let mut app = test_app();
    let mut row = holding("INFY", 408_065, 100.0, 110.0, 100.0, 0);
    row.mtf = Some(serde_json::from_value(serde_json::json!({"quantity":50,"used_quantity":0,"average_price":100.0,"value":5000.0,"initial_margin":2500.0})).unwrap());
    app.instruments = Some(std::sync::Arc::new(InstrumentStore::new(vec![
        master_inst("NSE", "NSE", "INFY", 408_065),
    ])));
    app.on_data(DataEvent::Holdings(Ok(vec![row])));
    app.show_pane(PaneId::PortfolioHoldings);
    for key in ['s', 'g'] {
        app.on_key(char_key(key));
        let Some(Modal::Ticket(ticket)) = app.modals.last() else {
            panic!("missing ticket")
        };
        assert_eq!(ticket.qty, "50");
        assert_eq!(super::PRODUCTS[ticket.product], "MTF");
        app.on_key(char_key_code(KeyCode::Esc));
    }
}

#[tokio::test]
async fn a_new_equity_gtt_can_change_a_remembered_product() {
    use super::test_support::{master_inst, open_ticket_state};
    use crate::tui::instruments::InstrumentStore;
    use crate::tui::ticket::TicketField;
    let mut app = test_app();
    app.instruments = Some(std::sync::Arc::new(InstrumentStore::new(vec![
        master_inst("BSE", "BSE", "INFY", 500_209),
    ])));
    app.default_product = Some(super::product_label_index("MTF"));
    app.open_gtt_ticket(
        super::Side::Buy,
        "BSE".into(),
        "INFY".into(),
        500_209,
        1,
        None,
        None,
        None,
        None,
    );
    assert_eq!(super::PRODUCTS[open_ticket_state(&app).product], "MTF");

    if let Some(Modal::Ticket(ticket)) = app.modals.last_mut() {
        ticket.focus_field(TicketField::Product);
    }
    app.on_key(char_key_code(KeyCode::Right));
    assert_eq!(super::PRODUCTS[open_ticket_state(&app).product], "CNC");
}

#[test]
fn an_unavailable_watchlist_catalog_never_implies_a_missing_name() {
    let state = crate::tui::marketwatch::State::remote(None, "AB1234".into(), None);
    assert!(!state.catalog_available());
    assert!(state.resolve("Core").is_err());
}

#[test]
fn duplicate_watchlist_names_have_distinct_id_actions() {
    use crate::tui::marketwatch::{Catalog, Section, Summary, WatchId};
    use crate::tui::palette::WatchlistCmd;
    let mut app = test_app();
    app.watch.set_catalog(Ok(Catalog {
        sections: vec![Section {
            items: vec![
                Summary {
                    id: WatchId::from("W1"),
                    name: "Core".into(),
                    is_static: false,
                },
                Summary {
                    id: WatchId::from("W2"),
                    name: "Core".into(),
                    is_static: false,
                },
            ],
        }],
    }));
    app.open_watchlist_manager();
    let Some(Modal::Palette(palette)) = app.modals.last() else {
        panic!("missing palette")
    };
    let ids: Vec<_> = palette
        .results
        .iter()
        .filter_map(|row| {
            let super::PaletteRow::Item {
                action: super::PaletteAction::Execute { item, .. },
                ..
            } = row
            else {
                return None;
            };
            let super::ExecItem::Watchlist(WatchlistCmd::SwitchId { id, .. }) = item.as_ref()
            else {
                return None;
            };
            Some(id.as_str())
        })
        .collect();
    assert_eq!(ids, ["W1", "W2"]);
}

fn fresh_buy_gtt() -> super::App {
    use super::test_support::ltp_tick;
    use kiteconnect::ticker::TickerEvent;

    let mut app = test_app();
    app.instruments = Some(Arc::new(InstrumentStore::new(vec![master_inst(
        "NSE", "NSE", "INFY", 408_065,
    )])));
    app.on_ws(TickerEvent::Connected);
    app.on_ws(TickerEvent::Ticks(vec![ltp_tick(408_065, 100.0)]));
    app.open_gtt_ticket(
        super::Side::Buy,
        "NSE".into(),
        "INFY".into(),
        408_065,
        1,
        Some("CNC"),
        None,
        None,
        None,
    );
    app
}

#[tokio::test]
async fn a_fresh_buy_gtt_seeds_the_limit_at_the_trigger() {
    let app = fresh_buy_gtt();
    let ticket = open_ticket_state(&app);
    assert_eq!(ticket.price, ticket.trigger);
    assert_eq!(ticket.price, "105.00");
}

#[tokio::test]
async fn sell_oco_defaults_are_independent_of_selection_order() {
    use KeyCode::{BackTab, Right, Tab};

    for keys in [
        &[Tab, Right, Tab, Right][..],
        &[Tab, Tab, Right, BackTab, Right],
    ] {
        let mut app = fresh_buy_gtt();
        for &key in keys {
            app.press(key);
        }
        app.press(KeyCode::Enter);
        let Some(Modal::Confirm(review)) = app.modals.last() else {
            panic!("expected GTT review after {keys:?}");
        };
        let (_, condition, orders) = crate::tui::ticket::gtt_wire_form(&review.action);
        assert_eq!(
            condition["trigger_values"],
            serde_json::json!([95.0, 105.0])
        );
        assert_eq!(orders[0]["transaction_type"], "SELL");
        assert_eq!(orders[0]["price"], 95.0);
        assert_eq!(orders[1]["price"], 105.0);
    }
}

#[tokio::test]
async fn switching_to_oco_keeps_an_edited_limit_with_its_trigger() {
    use KeyCode::{BackTab, Backspace, Char, Down, Right, Tab};

    // Type the last price over 105.00, or step the suggestion down one tick.
    let at_ltp = [Backspace, Backspace, Backspace, Backspace, Char('0')];
    for (edits, expected) in [(&at_ltp[..], "100"), (&[Down][..], "104.95")] {
        let mut app = fresh_buy_gtt();
        for key in [Tab, Right, Tab, Tab, Tab] {
            app.press(key);
        }
        for &key in edits {
            app.press(key);
        }
        for key in [BackTab, BackTab, Right] {
            app.press(key);
        }
        // A SELL that waits for a rise to 105 is the target, so the stop loss is new.
        let ticket = open_ticket_state(&app);
        assert_eq!((&*ticket.trigger2, &*ticket.price2), ("105.00", expected));
        assert_eq!((&*ticket.trigger, &*ticket.price), ("95.00", "95.00"));
    }
}

fn frame_buffer(app: &super::App) -> ratatui::buffer::Buffer {
    let mut terminal =
        ratatui::Terminal::new(ratatui::backend::TestBackend::new(W, H)).expect("test terminal");
    terminal
        .draw(|frame| super::ui::draw(frame, app))
        .expect("frame draws");
    terminal.backend().buffer().clone()
}

fn fg_of(buffer: &ratatui::buffer::Buffer, needle: &str) -> Option<ratatui::style::Color> {
    let area = buffer.area;
    (area.top()..area.bottom()).find_map(|y| {
        let line: String = (area.left()..area.right())
            .map(|x| buffer[(x, y)].symbol())
            .collect();
        let byte = line.find(needle)?;
        let x = u16::try_from(line[..byte].chars().count()).expect("column fits u16");
        Some(buffer[(area.left() + x, y)].fg)
    })
}

fn positions_app(net: Vec<crate::tui::data::Position>) -> super::App {
    let mut app = test_app();
    app.set_pane(PaneId::PortfolioPositions);
    app.on_data(DataEvent::Positions(Ok({
        let mut book = crate::tui::data::test_models::positions();
        book.net = net;
        book
    })));
    app
}

/// The words in the row of `BIGX`, without the row marker.
fn row_words(app: &super::App, width: u16) -> Vec<String> {
    let screen = screen(app, width, 40);
    let row = screen
        .split(['│', '\n'])
        .find(|cells| cells.contains("BIGX"))
        .unwrap_or_else(|| panic!("no BIGX at {width}:\n{screen}"));
    row.split_whitespace()
        .filter(|word| *word != "▶" && !word.contains("BIGX"))
        .map(String::from)
        .collect()
}

#[test]
fn books_show_a_large_number_whole_or_short_but_never_cut() {
    use super::test_support::holding;
    use crate::tui::data::test_models;

    let mut net = position("BIGX", 1, -1_072_125, -1_234_567.0, 1_234_500.0, 100.0);
    net.average_price = 1_234_567.0;
    net.m2m = net.pnl;
    let mut book = test_models::positions();
    book.net = vec![net];

    let held = holding(
        "BIGX",
        2,
        1_234_567.0,
        1_234_500.0,
        1_234_500.0,
        123_456_789,
    );

    let mut fund = test_models::mf();
    fund.tradingsymbol = "BIGX".into();
    fund.quantity = 123_456_789.125;
    fund.average_price = 1_234_567.5;
    fund.last_price = 1_234_500.5;

    let mut auction = test_models::auction();
    auction.tradingsymbol = "BIGX".into();
    auction.instrument_token = 3;
    auction.quantity = 123_456_789;
    auction.average_price = 1_234_567.0;
    auction.last_price = 1_234_500.0;

    let mut app = test_app();
    app.on_data(DataEvent::Positions(Ok(book)));
    app.on_data(DataEvent::Holdings(Ok(vec![held])));
    app.on_data(DataEvent::MfHoldings(Ok(vec![fund])));
    app.on_data(DataEvent::Auctions(Ok(vec![auction])));
    app.bids_pane
        .set_section(crate::tui::bids::Section::Auctions);

    let prices = ["12,34,567.00", "12,34,500.00"];
    for (pane, expected) in [
        (
            PaneId::PortfolioPositions,
            [&prices[..], &["-1072125", "-12.35L"]].concat(),
        ),
        (
            PaneId::OverviewPositions,
            [&prices[..], &["-1072125", "-12,34,567.00"]].concat(),
        ),
        (
            PaneId::PortfolioHoldings,
            [&prices[..], &["123456789"]].concat(),
        ),
        (PaneId::OverviewHoldings, vec!["12,34,500.00", "123456789"]),
        (
            PaneId::PortfolioMf,
            vec!["123456789.125", "1234567.500", "1234500.500", "-827.16Cr"],
        ),
        (PaneId::InvestBids, [&prices[..], &["123456789"]].concat()),
    ] {
        app.set_pane(pane);
        let whole = row_words(&app, 260);
        for number in expected {
            assert!(
                whole.iter().any(|word| word == number),
                "{pane:?} has no {number}: {whole:?}"
            );
        }
        // A narrower pane drops columns.
        for width in (60..260).step_by(7) {
            for word in row_words(&app, width) {
                assert!(whole.contains(&word), "{pane:?} at {width} shows {word}");
            }
        }
    }
}

#[test]
fn a_closed_position_greys_its_symbol_and_pnl() {
    let _theme = crate::tui::settings::theme_guard(
        crate::tui::settings::preset("kite").expect("kite theme"),
    );
    let app = positions_app(vec![
        position("LIVE", 1, 10, 123.0, 100.0, 100.0),
        position("SHUT", 2, 0, -45.5, 100.0, 100.0),
    ]);
    let buffer = frame_buffer(&app);
    let muted = Some(crate::tui::format::text_muted());
    assert_eq!(fg_of(&buffer, "NSE:SHUT"), muted, "closed symbol");
    assert_eq!(fg_of(&buffer, "-45.50"), muted, "closed P&L");
    assert_ne!(fg_of(&buffer, "NSE:LIVE"), muted, "open symbol");
    assert_ne!(fg_of(&buffer, "+123.00"), muted, "open P&L");
}

#[test]
fn a_closed_position_books_its_pnl_as_realized() {
    let app = positions_app(vec![
        position("LIVE", 1, 1, -1.0, 100.0, 100.0),
        position("SHUT", 2, 0, -650.0, 100.0, 100.0),
    ]);
    let text = screen(&app, W, H);
    assert!(text.contains("realized -₹650"), "{text}");
    assert!(text.contains("unrealized -₹1.00 "), "{text}");
}

#[tokio::test]
async fn enter_opens_the_selected_positions_chart() {
    let mut app = stocked();
    app.set_pane(PaneId::PortfolioPositions);
    app.on_key(char_key_code(KeyCode::Enter));
    assert_eq!(app.chart_panel_pane(), Some(PaneId::PortfolioPositions));
    assert_eq!(
        app.selected_chart_target()
            .map(|target| target.tradingsymbol),
        Some("BBB".to_string()),
        "P&L sort puts BBB first"
    );
    let key = SeriesKey::new(102, app.chart_pane.interval());
    assert_eq!(app.candle_requests.inflight(), Some(key));
    assert!(
        !app.watch_items()
            .iter()
            .any(|item| item.instrument_token == 102),
        "charting a position must not add it to the watchlist"
    );
    app.on_key(char_key_code(KeyCode::Enter));
    assert_eq!(app.chart_panel_pane(), None);
}

#[tokio::test]
async fn the_trading_chart_opens_any_instrument_without_the_watchlist() {
    let mut app = stocked();
    app.instruments = Some(Arc::new(InstrumentStore::new(vec![master_inst(
        "NSE", "NSE", "SBIN", 779_521,
    )])));
    app.switch_workspace(Preset::Trading);
    app.focus_pane(PaneId::TradingChart);
    app.on_key(char_key('/'));
    let Some(Modal::Search(search)) = app.modals.last() else {
        panic!("/ opens the instrument search: {:?}", app.modals.last())
    };
    assert_eq!(search.purpose, SearchPurpose::OpenChart);
    for c in "SBIN".chars() {
        app.on_key(char_key(c));
    }
    app.on_key(char_key_code(KeyCode::Enter));

    assert!(app.modals.is_empty());
    assert_eq!(app.focused_pane(), PaneId::TradingChart);
    let charted = |app: &super::App| {
        app.trading_chart
            .target()
            .map(|target| target.tradingsymbol.clone())
    };
    assert_eq!(charted(&app), Some("SBIN".to_string()));
    let key = SeriesKey::new(779_521, app.trading_chart.interval());
    assert!(
        app.candle_requests.inflight() == Some(key) || app.candle_requests.queued().contains(&key),
        "the picked instrument's candles are requested"
    );
    assert!(
        !app.watch_items()
            .iter()
            .any(|item| item.instrument_token == 779_521),
        "charting must not add the instrument to the watchlist"
    );

    app.move_selection_in(PaneId::TradingWatch, 1);
    assert_eq!(
        charted(&app),
        Some("RELIANCE".to_string()),
        "moving the watch cursor follows the list again"
    );
}

/// The row is already selected, so the cursor does not move.
#[tokio::test]
async fn picking_the_selected_watch_row_again_brings_the_chart_back() {
    type Pick<'a> = &'a dyn Fn(&mut App);
    let mut app = stocked();
    let infy = master_inst("NSE", "NSE", "INFY", 408_065);
    app.instruments = Some(Arc::new(InstrumentStore::new(vec![
        infy.clone(),
        master_inst("NSE", "NSE", "SBIN", 779_521),
    ])));
    app.switch_workspace(Preset::Trading);
    let picks: [(&str, Pick); 3] = [
        ("click", &|app| {
            render(app, 160, 45);
            let rows = region_of(app, |action| {
                matches!(
                    action,
                    ui::HitAction::Rows {
                        list: ui::HitList::Pane(PaneId::TradingWatch),
                        ..
                    }
                )
            });
            let text = screen(app, 160, 45);
            let line = text
                .lines()
                .position(|line| {
                    line.chars()
                        .take(usize::from(rows.rect.right()))
                        .collect::<String>()
                        .contains("INFY")
                })
                .expect("the row is on screen");
            click(
                app,
                160,
                45,
                rows.rect.x + 4,
                u16::try_from(line).expect("a screen row"),
            );
        }),
        ("up at the top", &|app| {
            app.focus_pane(PaneId::TradingWatch);
            app.press(KeyCode::Up);
        }),
        ("search", &|app| {
            app.select_or_add_watch(PaneId::TradingWatch, &infy);
        }),
    ];
    for (name, pick) in picks {
        app.open_instrument_chart(779_521);
        assert_eq!(app.trading_chart.token(), Some(779_521), "{name}");
        pick(&mut app);
        assert_eq!(app.trading_chart.token(), Some(408_065), "{name}");
        assert!(app.desired_subscriptions().contains_key(&408_065));
    }
}

fn order_detail_screen(order: Order) -> String {
    let mut app = test_app();
    app.modals
        .push(Modal::OrderDetail(Box::new(OrderDetailState {
            request: OrderHistoryRequest {
                order_id: order.order_id.clone(),
                seq: 1,
            },
            order,
            history: Some(Ok(Vec::new())),
            viewport: crate::tui::form::FormViewport::default(),
        })));
    screen(&app, W, H)
}

#[test]
fn order_detail_shows_the_exchange_order_id_or_why_it_is_missing() {
    let envelope: serde_json::Value =
        serde_json::from_str(include_str!("../../../mock_responses/orders.json")).expect("orders");
    let orders: Vec<Order> = serde_json::from_value(envelope["data"].clone()).expect("orders data");

    let filled = order_detail_screen(orders[1].clone());
    assert!(filled.contains("Exch ID    400000000000000"), "{filled}");
    assert!(
        filled.contains("Exch time  2021-05-31 15:20:28"),
        "{filled}"
    );

    let rejected = order_detail_screen(orders[3].clone());
    assert!(rejected.contains("Exch ID    not assigned"), "{rejected}");
    assert!(!rejected.contains("Exch time"), "{rejected}");
    assert!(rejected.contains("Insufficient funds."), "{rejected}");
}

#[tokio::test]
async fn a_rejected_autoslice_slice_is_reported() {
    let failed: serde_json::Value = serde_json::from_str(include_str!(
        "../../../mock_responses/autoslice_response.json"
    ))
    .expect("autoslice response");
    let mut placed = failed.clone();
    placed["data"]["children"]
        .as_array_mut()
        .expect("children")
        .remove(2);
    for (reply, level, text) in [
        (
            failed,
            ToastLevel::Error,
            "order placed: 1914227164488687616, 1 of 5 slices failed; Slice 4 failed: Insufficient funds. Required margin is 228365.92 but available margin is 228358.50. (MarginException)",
        ),
        (
            placed,
            ToastLevel::Success,
            "order placed: 1914227164488687616",
        ),
    ] {
        let server = httpmock::MockServer::start_async().await;
        let place = server
            .mock_async(|when, then| {
                when.method(httpmock::Method::POST)
                    .path("/orders/regular")
                    .form_urlencoded_tuple("autoslice", "true");
                then.status(200).json_body(reply);
            })
            .await;
        let (mut app, mut events) = mock_app(&server);
        app.list_contracts_for_test(&[("NSE", "INFY", 408_065)]);
        // Above the freeze quantity the ticket sends autoslice by itself.
        open_and_review(&mut app, "NSE", "INFY", 408_065, |state| {
            state.autoslice = false;
            state.freeze_quantity = Some(1800);
            state.qty = "9000".into();
            state.price = "1500".into();
        });
        app.on_key(char_key('y'));
        loop {
            let event = tokio::time::timeout(std::time::Duration::from_secs(5), events.recv())
                .await
                .expect("the order reply arrives")
                .expect("the event channel is open");
            if matches!(event, AppEvent::Data(DataEvent::OrderPlaced(_))) {
                app.on_event(event);
                break;
            }
        }
        let toast = app.toasts().back().expect("a toast");
        assert_eq!((toast.level, toast.text.as_str()), (level, text));
        place.assert_calls_async(1).await;
    }
}

/// A ticket for 1 INFY that Kite has taken only as an AMO, after its reply.
fn amo_needed(open: impl FnOnce(&mut App)) -> App {
    let mut app = listed_app();
    open_and_review(&mut app, "NSE", "INFY", 1, |state| {
        state.qty = "1".into();
        state.price = "1500".into();
    });
    app.on_key(char_key('y'));
    assert!(app.pending_action && app.modals.is_empty());
    open(&mut app);
    app.on_event(AppEvent::Data(DataEvent::AmoNeeded));
    assert!(!app.pending_action && !app.has_writes_in_flight());
    app
}

fn open_review(app: &App) -> &crate::tui::ticket::ConfirmState {
    match app.modals.last() {
        Some(Modal::Confirm(review)) => review,
        other => panic!("expected a review, got {other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn an_amo_is_sent_only_after_a_review_that_had_time_to_be_seen() {
    let mut app = amo_needed(|_| {});
    let review = open_review(&app);
    assert_eq!(
        review.lines.last(),
        Some(&("Variety".to_string(), "AMO".to_string()))
    );
    let form = crate::tui::ticket::wire_form(&review.action);
    assert!(form.contains(&("tag".to_string(), "switch_to_amo".to_string())));

    // A press meant for the screen before the review.
    for wait in [0, 100, 1_800] {
        render(&app, 100, 30);
        tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
        app.on_key(char_key('y'));
        assert!(!app.pending_action, "sent after {wait} ms");
    }
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    app.on_key(char_key('y'));
    assert!(app.pending_action);
}

#[tokio::test(start_paused = true)]
async fn a_press_that_waits_behind_a_slow_frame_does_not_confirm_an_amo() {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    use std::time::Duration;
    let seen = async || {
        let app = amo_needed(|_| {});
        render(&app, 100, 30);
        let drawn = tokio::time::Instant::now();
        tokio::time::sleep(Duration::from_secs(3)).await;
        (app, drawn)
    };
    for (after, sent) in [(50, false), (200, false), (1_900, false), (2_100, true)] {
        let at = |drawn| drawn + Duration::from_millis(after);
        for code in [KeyCode::Enter, KeyCode::Char('y')] {
            let (mut app, drawn) = seen().await;
            app.on_event(AppEvent::Key(char_key_code(code), at(drawn)));
            assert_eq!(app.pending_action, sent, "{code:?} {after}");
        }
        let (mut app, drawn) = seen().await;
        let yes = super::ui::HitAction::Key(char_key('y'));
        let button = super::test_support::region_of(&app, |action| action == yes).rect;
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: button.x,
            row: button.y,
            modifiers: KeyModifiers::NONE,
        };
        app.on_event(AppEvent::Mouse(click, at(drawn)));
        assert_eq!(app.pending_action, sent, "click {after}");
    }
}

#[tokio::test]
async fn an_amo_review_says_so_wherever_it_can_be_confirmed() {
    let app = amo_needed(|_| {});
    let mut confirmable = 0;
    for width in 4..=120 {
        for height in 8..=30 {
            let text = screen(&app, width, height);
            if open_review(&app).viewport.drawn() {
                confirmable += 1;
                assert!(text.contains("Review AMO"), "{width}x{height}\n{text}");
                assert!(
                    width < 40 || text.contains("Place AMO"),
                    "{width}x{height}\n{text}"
                );
            }
        }
    }
    assert!(confirmable > 0);
}

#[tokio::test(start_paused = true)]
async fn the_first_repeat_of_the_key_that_sent_the_order_does_not_confirm_the_amo() {
    use std::time::Duration;
    for delay in [500, 1_200, 1_900] {
        let mut app = listed_app();
        let (events_tx, mut events) = tokio::sync::mpsc::channel(64);
        app.events_tx = events_tx;
        open_and_review(&mut app, "NSE", "INFY", 1, |state| {
            state.qty = "1".into();
            state.price = "1500".into();
        });
        render(&app, 100, 30);
        app.on_event(AppEvent::key(char_key('y')));
        assert!(app.pending_action);
        tokio::time::sleep(Duration::from_millis(50)).await;
        app.on_event(AppEvent::Data(DataEvent::AmoNeeded));
        render(&app, 100, 30);
        tokio::time::sleep(Duration::from_millis(delay - 50)).await;
        app.on_event(AppEvent::key(char_key('y')));
        tokio::time::sleep(Duration::from_secs(1)).await;
        while let Ok(event) = events.try_recv() {
            app.on_event(event);
        }
        assert!(!app.pending_action, "sent by a repeat after {delay} ms");
        assert!(matches!(app.modals.last(), Some(Modal::Confirm(_))));
    }
}

#[tokio::test]
async fn an_order_refused_under_a_window_says_so_when_it_closes() {
    let mut app = amo_needed(|app| app.on_key(char_key('?')));
    assert_eq!(app.modals.len(), 1);
    assert!(!screen(&app, 80, 24).contains("order not placed"));
    app.toasts.back_mut().expect("a toast").at -= std::time::Duration::from_secs(6);
    app.on_event(AppEvent::key(char_key_code(KeyCode::Esc)));
    assert!(app.modals.is_empty());
    let text = screen(&app, 80, 24);
    assert!(text.contains("order not placed"), "{text}");

    app.toasts.back_mut().expect("a toast").at -= std::time::Duration::from_secs(6);
    app.on_event(AppEvent::key(char_key_code(KeyCode::Down)));
    assert!(!screen(&app, 80, 24).contains("order not placed"));
}

#[tokio::test]
async fn leaving_the_amo_review_returns_to_the_regular_ticket() {
    let mut app = amo_needed(|_| {});
    app.on_key(char_key_code(KeyCode::Esc));
    assert_eq!(open_ticket_state(&app).active_variety(), "regular");
    app.on_key(char_key_code(KeyCode::Enter));
    let review = open_review(&app);
    assert!(review.lines.iter().all(|(label, _)| label != "Variety"));
}

#[tokio::test]
async fn an_amo_review_never_comes_up_over_something_else() {
    let mut app = amo_needed(App::open_notes);
    assert!(matches!(app.modals.as_slice(), [Modal::Notes(_)]));
    let toast = app.toasts().back().expect("a toast");
    assert_eq!(toast.level, ToastLevel::Error);
    assert!(toast.text.contains("INFY"), "{}", toast.text);
    assert!(toast.text.contains("order not placed"), "{}", toast.text);

    app.on_event(AppEvent::Data(DataEvent::AmoNeeded));
    assert_eq!(app.modals.len(), 1, "the ticket is gone");

    // The same answer to another order within the time that hides repeated errors.
    let shown = app.toasts().len();
    app.modals.clear();
    open_and_review(&mut app, "NSE", "INFY", 1, |state| {
        state.qty = "1".into();
        state.price = "1500".into();
    });
    app.on_key(char_key('y'));
    app.open_notes();
    app.on_event(AppEvent::Data(DataEvent::AmoNeeded));
    assert_eq!(app.toasts().len(), shown + 1);
}

#[tokio::test]
async fn kite_gets_the_amo_only_after_the_second_review() {
    let server = httpmock::MockServer::start_async().await;
    let regular = server
        .mock_async(|when, then| {
            when.method(httpmock::Method::POST).path("/orders/regular");
            then.status(400).json_body(serde_json::json!({
                "status": "error",
                "error_type": "InputException",
                "message": "Markets are closed.",
                "data": { "hints": ["switch_to_amo"] },
            }));
        })
        .await;
    let amo = server
        .mock_async(|when, then| {
            when.method(httpmock::Method::POST)
                .path("/orders/amo")
                .form_urlencoded_tuple("tag", "switch_to_amo")
                .form_urlencoded_tuple("quantity", "1")
                .form_urlencoded_tuple("price", "1500");
            then.status(200).json_body(serde_json::json!({
                "status": "success",
                "data": { "order_id": "151220000000000" },
            }));
        })
        .await;
    let (mut app, mut events) = mock_app(&server);
    app.list_contracts_for_test(&[("NSE", "INFY", 408_065)]);
    open_and_review(&mut app, "NSE", "INFY", 408_065, |state| {
        state.qty = "1".into();
        state.price = "1500".into();
    });
    let mut reply = async |app: &mut App| loop {
        let event = tokio::time::timeout(std::time::Duration::from_secs(5), events.recv())
            .await
            .expect("the order reply arrives")
            .expect("the event channel is open");
        let done = matches!(
            event,
            AppEvent::Data(DataEvent::OrderPlaced(_) | DataEvent::AmoNeeded)
        );
        app.on_event(event);
        if done {
            break;
        }
    };
    app.on_key(char_key('y'));
    reply(&mut app).await;
    regular.assert_calls_async(1).await;
    amo.assert_calls_async(0).await;

    render(&app, 100, 30);
    tokio::time::sleep(std::time::Duration::from_millis(2_050)).await;
    app.on_key(char_key('y'));
    reply(&mut app).await;
    let toast = app.toasts().back().expect("a toast");
    assert_eq!(
        (toast.level, toast.text.as_str()),
        (ToastLevel::Success, "order placed: 151220000000000")
    );
    regular.assert_calls_async(1).await;
    amo.assert_calls_async(1).await;
}

#[test]
fn every_text_box_has_a_cursor_and_keeps_it_in_view() {
    fn input(app: &App) -> String {
        match app.modals.last() {
            Some(Modal::Search(state)) => state.input.to_string(),
            Some(Modal::Palette(state)) => state.input.to_string(),
            Some(Modal::ThemePicker(state)) => state.input.to_string(),
            other => panic!("expected a text box, got {other:?}"),
        }
    }
    let _guard = crate::tui::settings::theme_guard(crate::tui::settings::Theme::DEFAULT);
    let long = format!("START{}FINISH", "x".repeat(90));
    for open in ['/', ':', 'T'] {
        let mut app = test_app();
        app.set_pane(PaneId::TradingWatch);
        app.on_key(char_key(open));
        app.on_event(AppEvent::Paste(long.clone()));
        let end = screen(&app, 80, 24);
        assert!(end.contains("FINISH") && !end.contains("START"), "{end}");

        app.on_key(char_key_code(KeyCode::Home));
        let start = screen(&app, 80, 24);
        assert!(
            start.contains("START") && !start.contains("FINISH"),
            "{start}"
        );

        app.on_key(char_key_code(KeyCode::Delete));
        app.on_key(char_key_code(KeyCode::Right));
        app.on_key(char_key('e'));
        assert!(input(&app).starts_with("TeART"), "{}", input(&app));
        app.on_key(char_key_code(KeyCode::End));
        app.on_key(char_key_code(KeyCode::Left));
        app.on_key(char_key_code(KeyCode::Backspace));
        assert!(input(&app).ends_with("FINIH"), "{}", input(&app));
    }
}

#[test]
fn the_theme_filter_keeps_its_box_and_its_selection() {
    let _guard = crate::tui::settings::theme_guard(crate::tui::settings::Theme::DEFAULT);
    let mut app = test_app();
    app.on_key(char_key('T'));
    app.on_event(AppEvent::Paste("لا".repeat(5)));
    let shown = screen(&app, 80, 24);
    let row = shown.lines().find(|line| line.contains("Filter"));
    assert!(row.is_some_and(|row| row.contains(']')), "{shown}");

    let selected = |app: &App| match app.modals.last() {
        Some(Modal::ThemePicker(state)) => state.selected,
        other => panic!("expected the theme picker, got {other:?}"),
    };
    let mut app = test_app();
    for code in [
        KeyCode::Char('T'),
        KeyCode::Char('o'),
        KeyCode::Down,
        KeyCode::Down,
        KeyCode::Home,
        KeyCode::Delete,
    ] {
        app.on_key(char_key_code(code));
    }
    assert_eq!(selected(&app), 2);
}

#[test]
fn a_command_changed_in_the_middle_is_read_again() {
    let mut app = listed_app();
    app.on_key(char_key(':'));
    app.on_event(AppEvent::Paste("buy NSE:INFY 5".into()));
    app.on_key(char_key_code(KeyCode::Home));
    for _ in 0..3 {
        app.on_key(char_key_code(KeyCode::Delete));
    }
    for c in "sell".chars() {
        app.on_key(char_key(c));
    }
    app.on_key(char_key_code(KeyCode::Enter));
    let ticket = open_ticket_state(&app);
    assert_eq!((ticket.side, &*ticket.qty), (Side::Sell, "5"));
}

/// Every view of text that is taller than a terminal of 20 rows, with its first
/// and last row.
fn tall_views() -> Vec<(&'static str, App, &'static str, &'static str)> {
    let mut indices = test_app();
    let rows: Vec<_> = (10u32..40)
        .map(|n| crate::tui::marketwatch::WatchItem {
            exchange: "NSE".into(),
            tradingsymbol: format!("INDEX {n}"),
            instrument_token: n,
            segment: "INDICES".into(),
            ..Default::default()
        })
        .collect();
    indices.set_watch_for_test(crate::tui::marketwatch::State::test_loaded(rows));
    for token in 10..40 {
        let tick = super::test_support::ltp_tick(token, 100.0);
        indices.ticks.insert(token, tick);
    }
    indices.set_workspace(Preset::Overview);
    indices.focus_pane_for_test(PaneId::OverviewIndices);

    let mut movers = test_app();
    let mover = |symbol: String| crate::tui::data::ScreenerRow {
        tradingsymbol: symbol,
        last_price: 100.0,
        change_percent: 1.0,
        volume: 1_000.0,
    };
    movers.movers = Some(crate::tui::data::Movers::Pair {
        gainers: (0..5).map(|n| mover(format!("GAINER{n}"))).collect(),
        losers: (0..5).map(|n| mover(format!("LOSER{n}"))).collect(),
    });
    movers.set_workspace(Preset::Overview);
    movers.focus_pane_for_test(PaneId::OverviewMovers);

    let mut funds = test_app();
    funds.funds = Some(crate::tui::data::test_models::funds());
    funds.set_workspace(Preset::Portfolio);
    funds.focus_pane_for_test(PaneId::PortfolioFunds);

    let mut funds_modal = test_app();
    funds_modal.funds = Some(crate::tui::data::test_models::funds());
    funds_modal.on_key(char_key('F'));

    let mut detail = test_app();
    let order = super::test_support::sample_order("OPEN");
    let history = (0..9)
        .map(|n| {
            let mut entry = order.clone();
            entry.status = format!("STEP {n}");
            entry
        })
        .collect();
    detail
        .modals
        .push(Modal::OrderDetail(Box::new(OrderDetailState {
            request: OrderHistoryRequest {
                order_id: order.order_id.clone(),
                seq: 1,
            },
            order,
            history: Some(Ok(history)),
            viewport: crate::tui::form::FormViewport::default(),
        })));

    vec![
        ("Indices", indices, "INDEX 10", "INDEX 39"),
        ("Movers", movers, "GAINER0", "LOSER4"),
        ("Funds pane", funds, "Available", "Net"),
        ("Funds modal", funds_modal, "Available", "Net"),
        ("Order detail", detail, "Symbol", "STEP 8"),
    ]
}

/// The reviews that are taller than a terminal of 20 rows, as in `tall_views`.
fn tall_reviews() -> Vec<(&'static str, App, &'static str, &'static str)> {
    let mut confirm = test_app();
    confirm
        .modals
        .push(Modal::Confirm(super::modals::confirm::tests::long_review()));

    let mut ato = test_app();
    let mut alert = ato_alert();
    alert.basket.as_mut().expect("a basket").items = (0..15)
        .map(|n| super::test_support::basket_item(n, &format!("ORDER{n}"), n))
        .collect();
    ato.open_alert_edit(&alert);
    if let Some(Modal::Alert(form)) = ato.modals.last_mut() {
        form.stage = super::AlertFormStage::Review;
    }

    vec![
        ("Confirm", confirm, "Row 0", "Deletes this note"),
        ("ATO review", ato, "Orders armed", "while the terminal"),
    ]
}

#[test]
fn a_tall_review_names_the_keys_that_scroll_it() {
    for (name, app, ..) in tall_reviews() {
        for width in [80, 40] {
            let shown = screen(&app, width, 20);
            assert!(shown.contains("j/k Scroll"), "{name} at {width}: {shown}");
        }
    }
    let mut app = test_app();
    app.modals
        .push(Modal::Confirm(super::modals::confirm::tests::long_review()));
    let shown = screen(&app, 80, 60);
    assert!(!shown.contains("Scroll"), "nothing to scroll: {shown}");
}

fn assert_keys_scroll(views: Vec<(&'static str, App, &'static str, &'static str)>) {
    use KeyCode::{Char, Down, End, Home, PageDown, PageUp, Up};
    // Only a modal reads PgUp, PgDn, Home and End.
    let pane_keys: [(&[KeyCode], &[KeyCode]); 4] = [
        (&[Char('j'); 40], &[Char('k'); 40]),
        (&[Down; 40], &[Up; 40]),
        (&[Char('G')], &[Char('g')]),
        (&[Char('G')], &[Char('k'); 40]),
    ];
    let modal_keys: [(&[KeyCode], &[KeyCode]); 2] =
        [(&[PageDown; 4], &[PageUp; 4]), (&[End], &[Home])];
    for (name, mut app, first, last) in views {
        let modal = !app.modals.is_empty();
        let top = screen(&app, 80, 20);
        assert!(top.contains(first), "{name}: {top}");
        assert!(!top.contains(last), "{name} is not tall enough: {top}");
        let keys = pane_keys.iter().chain(modal_keys.iter().filter(|_| modal));
        for (down, up) in keys {
            for key in *down {
                app.on_key(char_key_code(*key));
            }
            // A key may come before the next draw.
            app.on_key(char_key_code(up[0]));
            assert!(!screen(&app, 80, 20).contains(last), "{name} {:?}", up[0]);
            app.on_key(char_key_code(down[0]));
            let end = screen(&app, 80, 20);
            assert!(end.contains(last), "{name} {:?}: {end}", down[0]);
            app.on_key(char_key_code(up[0]));
            assert_ne!(screen(&app, 80, 20), end, "{name} {:?} is stuck", up[0]);
            for key in *up {
                app.on_key(char_key_code(*key));
            }
            assert_eq!(screen(&app, 80, 20), top, "{name} {:?}", up[0]);
            assert!(!app.pending_action, "{name} {:?} sent a request", up[0]);
        }
    }
}

#[test]
fn a_view_taller_than_the_terminal_scrolls_to_its_last_row() {
    assert_keys_scroll(tall_views());
}

#[test]
fn a_tall_review_scrolls_to_its_last_row_and_sends_nothing() {
    assert_keys_scroll(tall_reviews());
}

#[test]
fn a_tall_popup_leaves_its_hints_in_view_and_clickable() {
    for size in [(80, 24), (80, 20), (60, 15)] {
        for (name, mut app, ..) in tall_views() {
            if app.modals.is_empty() {
                continue;
            }
            let shown = screen(&app, size.0, size.1);
            let hints = shown.lines().last().unwrap();
            let at = hints.find("Esc:close").expect(name);
            let column = u16::try_from(hints[..at].chars().count()).unwrap();
            super::test_support::click(&mut app, size.0, size.1, column, size.1 - 1);
            assert!(app.modals.is_empty(), "{name} at {size:?}: {shown}");
        }
    }
}

#[test]
fn order_detail_shows_the_first_step_of_a_long_history() {
    let (_, mut app, ..) = tall_views().pop().unwrap();
    assert!(screen(&app, 80, 60).contains("STEP 0"));
    let mut seen = String::new();
    for _ in 0..20 {
        seen += &screen(&app, 80, 20);
        app.on_key(char_key('j'));
    }
    for step in 0..9 {
        assert!(seen.contains(&format!("STEP {step}")), "step {step}");
    }
}

#[test]
fn the_wheel_scrolls_a_view_taller_than_the_terminal() {
    for (name, mut app, first, last) in tall_views().into_iter().chain(tall_reviews()) {
        let top = screen(&app, 80, 20);
        let (row, line) = top
            .lines()
            .enumerate()
            .find(|(_, line)| line.contains(first))
            .expect("the first row is on screen");
        let column = line[..line.find(first).unwrap()].chars().count();
        let at = (u16::try_from(column).unwrap(), u16::try_from(row).unwrap());
        for _ in 0..40 {
            super::test_support::scroll(&mut app, 80, 20, at.0, at.1, true);
        }
        let end = screen(&app, 80, 20);
        assert!(end.contains(last), "{name}: {end}");
    }
}

#[test]
fn the_movers_keep_their_header_while_they_scroll() {
    let (_, mut app, ..) = tall_views().swap_remove(1);
    app.on_key(char_key('G'));
    let end = screen(&app, 80, 20);
    assert!(end.contains("LOSER4") && end.contains("CHG%"), "{end}");
}

/// The event log and the notes list, each with four rows whose text ends in `END`.
fn lists_with_a_long_text() -> [(&'static str, App); 2] {
    let text = |row: u64| format!("row {row} {}END{row}", "word ".repeat(60));
    let mut events = test_app();
    let mut notes = test_app();
    for row in 0..4 {
        events.toast(ToastLevel::Info, text(3 - row));
        notes.notes.upsert(None, &text(3 - row), None, 1_000 + row);
    }
    events.toggle_event_log();
    notes.open_notes();
    [("Event log", events), ("Notes", notes)]
}

fn selected_row(app: &App) -> usize {
    match app.modals.last() {
        Some(Modal::EventLog(state)) => state.selected,
        Some(Modal::Notes(state)) => state.selected,
        other => panic!("expected a list, got {other:?}"),
    }
}

#[test]
fn a_list_jumps_to_its_ends_and_scrolls_the_text_of_its_row() {
    use KeyCode::{Char, Down, End, Home, PageDown, PageUp};
    for (name, mut app) in lists_with_a_long_text() {
        let top = screen(&app, 80, 24);
        assert!(!top.contains("END0"), "{name}: {top}");
        for (key, row) in [(End, 3), (Home, 0), (Char('G'), 3), (Char('g'), 0)] {
            app.on_key(char_key_code(key));
            assert_eq!(selected_row(&app), row, "{name} {key:?}");
        }

        for _ in 0..10 {
            app.on_key(char_key_code(PageDown));
        }
        let end = screen(&app, 80, 24);
        assert!(end.contains("END0"), "{name}: {end}");
        assert_eq!(selected_row(&app), 0, "{name}: PgDn moved the selection");
        for _ in 0..10 {
            app.on_key(char_key_code(PageUp));
        }
        assert_eq!(screen(&app, 80, 24), top, "{name}");

        app.on_key(char_key_code(PageDown));
        app.on_key(char_key_code(Down));
        app.on_key(char_key_code(Home));
        assert_eq!(
            screen(&app, 80, 24),
            top,
            "{name}: a new row starts at its top"
        );

        let line = top.lines().position(|line| line.contains("Selected "));
        let line = u16::try_from(line.expect("a detail")).unwrap() + 1;
        for _ in 0..10 {
            super::test_support::scroll(&mut app, 80, 24, 20, line, true);
        }
        let end = screen(&app, 80, 24);
        assert!(end.contains("END0"), "{name}, the wheel: {end}");
        assert_eq!(
            selected_row(&app),
            0,
            "{name}: the wheel moved the selection"
        );
    }
}

#[test]
fn another_note_in_the_selected_row_starts_at_its_top() {
    let (_, mut app) = lists_with_a_long_text().into_iter().next_back().unwrap();
    render(&app, 80, 24);
    app.on_key(char_key_code(KeyCode::PageDown));
    app.on_key(char_key('d'));
    render(&app, 80, 24);
    app.on_key(char_key('y'));
    let shown = screen(&app, 80, 24);
    assert_eq!(shown.matches("row 1 word").count(), 2, "{shown}");

    app.on_key(char_key_code(KeyCode::PageDown));
    app.on_key(char_key('N'));
    app.on_event(AppEvent::Paste(format!("fresh {}", "word ".repeat(60))));
    app.on_key(char_key_code(KeyCode::Esc));
    let shown = screen(&app, 80, 24);
    assert_eq!(shown.matches("fresh word").count(), 2, "{shown}");
}

fn alert_with_six_triggers(zoomed: bool) -> App {
    let mut app = test_app();
    let alerts: Vec<_> = (0..3)
        .map(|n| server_alert(&format!("ALERT{n}"), "NSE", ">=", 100.0))
        .collect();
    let triggers = (0..6)
        .map(|n| {
            let mut row = crate::tui::data::test_models::history();
            row.condition = format!("CONDITION {n}");
            row
        })
        .collect();
    app.alert_history = Some(super::AlertHistoryState {
        uuid: alerts[0].uuid.clone(),
        request: crate::tui::data::AlertRequestId(1),
        label: "ALERT0".into(),
        triggers: Some(Ok(triggers)),
        basket_len: None,
        view: crate::tui::form::FormViewport::default(),
    });
    app.set_alerts(alerts);
    if zoomed {
        app.set_pane(PaneId::OrdersAlerts);
    } else {
        app.set_workspace(Preset::Orders);
        app.focus_pane_for_test(PaneId::OrdersAlerts);
    }
    app
}

#[test]
fn the_trigger_history_scrolls_to_its_last_trigger() {
    use KeyCode::{PageDown, PageUp};
    for zoomed in [false, true] {
        let mut app = alert_with_six_triggers(zoomed);
        let top = screen(&app, 80, 24);
        assert!(top.contains("CONDITION 0"), "{top}");
        assert!(!top.contains("CONDITION 5"), "{top}");
        assert!(top.contains("PgUp/PgDn scroll"), "{top}");

        let mut seen = top.clone();
        for _ in 0..20 {
            app.on_key(char_key_code(PageDown));
            seen += &screen(&app, 80, 24);
        }
        for n in 0..6 {
            assert!(seen.contains(&format!("CONDITION {n}")), "{n}: {seen}");
        }
        assert_eq!(app.pane_row(PaneId::OrdersAlerts), 0, "the selection stays");
        for _ in 0..20 {
            app.on_key(char_key_code(PageUp));
        }
        assert_eq!(screen(&app, 80, 24), top);

        app.on_key(char_key('j'));
        assert_eq!(app.pane_row(PaneId::OrdersAlerts), 1, "j moves the alerts");
        app.on_key(char_key_code(KeyCode::Esc));
        assert!(!screen(&app, 80, 24).contains("PgUp/PgDn"));
    }
}

#[test]
fn the_wheel_and_a_click_reach_the_trigger_history() {
    let mut app = alert_with_six_triggers(false);
    let row = |app: &App| {
        let shown = screen(app, 160, 60);
        let at = shown.lines().position(|line| line.contains("CONDITION 0"));
        let line = shown.lines().nth(at.expect("a trigger")).unwrap();
        let column = line[..line.find("CONDITION 0").unwrap()].chars().count();
        (
            u16::try_from(column).unwrap(),
            u16::try_from(at.unwrap()).unwrap(),
        )
    };
    app.focus_pane_for_test(PaneId::OrdersBook);
    let (column, line) = row(&app);
    super::test_support::click(&mut app, 160, 60, column, line);
    assert_eq!(app.focused_pane(), PaneId::OrdersAlerts);

    app.focus_pane_for_test(PaneId::OrdersBook);
    for _ in 0..20 {
        super::test_support::scroll(&mut app, 160, 60, column, line, true);
    }
    let end = screen(&app, 160, 60);
    assert!(end.contains("CONDITION 5"), "{end}");
    assert_eq!(app.focused_pane(), PaneId::OrdersAlerts);
    assert_eq!(app.pane_row(PaneId::OrdersAlerts), 0, "the selection stays");
}
