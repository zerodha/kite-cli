use super::super::{App, Modal, ToastLevel};
use crate::tui::data::{self, Order};
use crate::tui::ticket::{ConfirmState, PendingAction};
use crate::tui::workspace::PaneId;

impl App {
    pub(in crate::tui::app) fn on_orders_cancelled(&mut self, result: &data::BatchResult<String>) {
        self.pending_action = false;
        let released_positions = !result.done.is_empty();
        let level = if result.failures.is_empty() {
            ToastLevel::Success
        } else {
            ToastLevel::Error
        };
        self.toast_result(level, result.summary("order", "orders", "cancelled"));

        data::spawn_refresh_orders(self.client.clone(), self.events_tx.clone());
        if released_positions {
            data::spawn_refresh_positions(self.client.clone(), self.events_tx.clone());
        }
    }

    pub(in crate::tui::app) fn toggle_selected_order_mark(&mut self, pane: PaneId) {
        let Some(order) = self.selected_order_in(pane) else {
            self.refuse_lost_order(pane);
            return;
        };
        if !data::order_is_open(order) {
            return;
        }
        let order_id = order.order_id.clone();
        if let Some(instance) = self.orders_instance_mut(pane) {
            instance.toggle_mark(order_id);
        }
    }

    pub(in crate::tui::app) fn toggle_all_open_order_marks(&mut self, pane: PaneId) {
        let open_order_ids: Vec<String> = self
            .orders
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter(|order| data::order_is_open(order))
            .map(|order| order.order_id.clone())
            .collect();
        if let Some(instance) = self.orders_instance_mut(pane) {
            instance.toggle_marks(open_order_ids);
        }
    }

    pub(in crate::tui::app) fn marked_open_orders(&self, pane: PaneId) -> Vec<Order> {
        let (Some(orders), Some(instance)) = (self.orders.as_ref(), self.orders_pane_of(pane))
        else {
            return Vec::new();
        };
        self.orders_order_in(pane)
            .into_iter()
            .filter_map(|index| orders.get(index))
            .filter(|order| data::order_is_open(order) && instance.is_marked(&order.order_id))
            .cloned()
            .collect()
    }

    pub fn is_order_marked_in(&self, pane: PaneId, order_id: &str) -> bool {
        self.orders_pane_of(pane)
            .is_some_and(|instance| instance.is_marked(order_id))
    }

    pub(in crate::tui::app) fn reconcile_marked_orders(&mut self, orders: &[Order]) {
        let still_open = |order_id: &str| {
            orders
                .iter()
                .any(|order| order.order_id.as_str() == order_id && data::order_is_open(order))
        };
        self.books.orders.retain_marks(still_open);
        self.books.trading_orders.retain_marks(still_open);
    }

    pub(in crate::tui::app) fn open_orders_cancel_confirm(
        &mut self,
        orders: &[Order],
        batch: bool,
    ) {
        let Some(first) = orders.first() else {
            return;
        };
        let targets = orders
            .iter()
            .map(|order| data::CancelOrderTarget {
                parent_order_id: order.parent_order_id.clone(),
                variety: if order.variety.is_empty() {
                    "regular".to_string()
                } else {
                    order.variety.clone()
                },
                order_id: order.order_id.clone(),
            })
            .collect();

        let (title, lines) = if batch {
            let lines = batch_review_lines(
                "Orders",
                "Order",
                orders.iter().map(|order| {
                    format!(
                        "{} · {}:{}",
                        order.order_id, order.exchange, order.tradingsymbol
                    )
                }),
            );
            let noun = if orders.len() == 1 { "order" } else { "orders" };
            (format!("Cancel {} {noun}", orders.len()), lines)
        } else {
            (
                "Cancel order".to_string(),
                vec![
                    ("Order".to_string(), first.order_id.clone()),
                    (
                        "Symbol".to_string(),
                        format!("{}:{}", first.exchange, first.tradingsymbol),
                    ),
                    (
                        "Side".to_string(),
                        format!("{} {}", first.transaction_type, first.quantity),
                    ),
                    ("Status".to_string(), first.status.clone()),
                ],
            )
        };

        self.modals
            .push(Modal::Confirm(Box::new(ConfirmState::plain(
                title,
                lines,
                PendingAction::CancelOrders { targets },
            ))));
    }
}

/// The review of a batch: how many rows, the first few, and how many more.
pub(in crate::tui::app) fn batch_review_lines(
    count_label: &str,
    row_label: &str,
    rows: impl ExactSizeIterator<Item = String>,
) -> Vec<(String, String)> {
    const PREVIEW_LIMIT: usize = 6;
    let count = rows.len();
    let mut lines = Vec::with_capacity(PREVIEW_LIMIT + 2);
    lines.push((count_label.to_string(), count.to_string()));
    lines.extend(
        rows.take(PREVIEW_LIMIT)
            .map(|row| (row_label.to_string(), row)),
    );
    let hidden = count.saturating_sub(PREVIEW_LIMIT);
    if hidden > 0 {
        lines.push(("More".to_string(), format!("… and {hidden} more")));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::super::super::test_support::{
        H, W, char_key, master_inst, mock_app, press_at, region_of, render, sample_order, screen,
        test_app,
    };
    use super::super::super::{App, Modal, ui};
    use crate::tui::data::{self, DataEvent, Order};
    use crate::tui::instruments::InstrumentStore;
    use crate::tui::ticket::PendingAction;
    use crate::tui::workspace::{PaneId, Preset};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use std::sync::Arc;

    #[test]
    fn key_orders_cancel_is_noop_when_trading_disabled() {
        let mut app = test_app();
        app.orders = Some(vec![sample_order("OPEN")]);
        app.ws_fatal = Some("access token expired".to_string());
        app.key_pane(PaneId::OrdersBook, char_key('x'));
        assert!(
            app.modals.is_empty(),
            "cancel confirm must not open while trading is disabled"
        );
    }

    #[test]
    fn key_orders_cancel_opens_confirm_when_enabled() {
        let mut app = test_app();
        app.orders = Some(vec![sample_order("OPEN")]);
        app.key_pane(PaneId::OrdersBook, char_key('x'));
        assert_eq!(app.modals.len(), 1, "cancel confirm should open normally");
    }

    #[test]
    fn simplification_regression_one_marked_order_has_a_singular_title() {
        let mut app = test_app();
        app.set_pane(PaneId::OrdersBook);
        app.orders = Some(vec![sample_order("OPEN")]);
        app.on_key(char_key(' '));
        app.on_key(char_key('x'));
        let Some(Modal::Confirm(confirm)) = app.modals.last() else {
            panic!("marked cancellation opens a review");
        };
        assert_eq!(confirm.title, "Cancel 1 order");
        assert_eq!(confirm.lines[0], ("Orders".to_string(), "1".to_string()));
    }

    #[tokio::test]
    async fn a_cancellation_review_too_small_to_show_cannot_be_confirmed() {
        let affirmative = |action: ui::HitAction| {
            matches!(action, ui::HitAction::Key(key)
                if matches!(key.code, KeyCode::Char('y') | KeyCode::Enter))
        };
        let mut app = test_app();
        app.orders = Some(vec![sample_order("OPEN")]);
        app.key_pane(PaneId::OrdersBook, char_key('x'));
        let tiny = screen(&app, 80, 7);
        assert!(!tiny.contains("y/Enter"), "{tiny}");
        assert!(
            !app.hit
                .borrow()
                .hints
                .iter()
                .any(|hint| affirmative(hint.action)),
            "the hint line offers a send it cannot show"
        );
        app.on_key(char_key('y'));
        assert!(!app.pending_action, "cancelled from a resize notice");

        render(&app, W, H);
        render(&app, 80, 7);
        app.on_key(char_key('y'));
        assert!(!app.pending_action, "an earlier frame vouched for this one");
        assert!(matches!(app.modals.last(), Some(Modal::Confirm(_))));

        render(&app, W, H);
        app.on_key(char_key('y'));
        assert!(
            app.pending_action,
            "a review with room for its contract sends"
        );
    }

    #[test]
    fn order_marks_follow_ids_across_sort_and_refresh() {
        let mut app = test_app();
        let mut first = sample_order("OPEN");
        first.order_id = "OID1".into();
        first.order_timestamp = "2024-01-01T10:00:00".parse().expect("timestamp");
        first.tradingsymbol = "ZZZ".into();
        let mut second = sample_order("OPEN");
        second.order_id = "OID2".into();
        second.order_timestamp = "2024-01-01T09:00:00".parse().expect("timestamp");
        second.tradingsymbol = "AAA".into();
        app.orders = Some(vec![first.clone(), second.clone()]);
        app.set_pane(PaneId::OrdersBook);

        app.key_pane(PaneId::OrdersBook, char_key(' '));
        assert!(app.is_order_marked_in(PaneId::OrdersBook, "OID1"));
        assert!(!app.is_order_marked_in(PaneId::OrdersBook, "OID2"));

        app.cycle_sort(PaneId::OrdersBook);
        app.cycle_sort(PaneId::OrdersBook);
        assert_eq!(app.orders_order_in(PaneId::OrdersBook), vec![1, 0]);
        assert!(app.is_order_marked_in(PaneId::OrdersBook, "OID1"));
        assert!(!app.is_order_marked_in(PaneId::OrdersBook, "OID2"));

        app.on_data(DataEvent::Orders(Ok(vec![second.clone(), first.clone()])));
        assert!(app.is_order_marked_in(PaneId::OrdersBook, "OID1"));
        assert!(!app.is_order_marked_in(PaneId::OrdersBook, "OID2"));

        first.status = "CANCELLED".into();
        app.on_data(DataEvent::Orders(Ok(vec![first, second])));
        assert!(!app.is_order_marked_in(PaneId::OrdersBook, "OID1"));
        assert!(!app.is_order_marked_in(PaneId::OrdersBook, "OID2"));
    }

    /// Open orders A, B and C with finished ones between them. Trading lists
    /// C, B, A, newest first.
    fn mixed_orders() -> Vec<Order> {
        [
            ("A", "OPEN"),
            ("DONE1", "COMPLETE"),
            ("B", "TRIGGER PENDING"),
            ("DONE2", "REJECTED"),
            ("C", "AMO REQ RECEIVED"),
            ("DONE3", "CANCELLED"),
        ]
        .into_iter()
        .enumerate()
        .map(|(minute, (id, status))| {
            let mut order = sample_order(status);
            order.order_id = id.into();
            order.tradingsymbol = format!("SYM{id}");
            order.order_timestamp = format!("2026-09-25T09:1{minute}:00")
                .parse()
                .expect("timestamp");
            order
        })
        .collect()
    }

    fn trading_orders_app(orders: Vec<Order>) -> App {
        let mut app = test_app();
        app.set_workspace(Preset::Trading);
        app.focus_pane_for_test(PaneId::TradingOrders);
        app.on_data(DataEvent::Orders(Ok(orders)));
        app
    }

    /// The order IDs that `x` asks to cancel, or none when it opens nothing.
    fn cancel_ids(app: &mut App) -> Vec<String> {
        app.on_key(char_key('x'));
        match app.modals.pop() {
            Some(Modal::Confirm(confirm)) => match confirm.action {
                PendingAction::CancelOrders { targets } => {
                    targets.into_iter().map(|target| target.order_id).collect()
                }
                other => panic!("not a cancel: {other:?}"),
            },
            None => Vec::new(),
            Some(other) => panic!("not a confirm: {other:?}"),
        }
    }

    #[test]
    fn trading_cancels_the_open_order_on_the_row_and_never_a_hidden_one() {
        let mut app = trading_orders_app(mixed_orders());
        let text = screen(&app, W, H);
        assert!(text.contains("> Open orders (3)"), "{text}");
        assert!(!text.contains("SYMDONE"), "{text}");

        for id in ["C", "B", "A", "A"] {
            assert_eq!(cancel_ids(&mut app), [id]);
            app.on_key(char_key('j'));
        }

        render(&app, W, H);
        let rows = region_of(&app, |action| {
            matches!(
                action,
                ui::HitAction::Rows {
                    list: ui::HitList::Pane(PaneId::TradingOrders),
                    ..
                }
            )
        });
        assert_eq!(rows.rect.height, 3, "only the listed rows take clicks");
        press_at(&mut app, rows.rect.x + 5, rows.rect.y + 1);
        assert_eq!(cancel_ids(&mut app), ["B"]);

        app.on_key(char_key('S'));
        assert_eq!(cancel_ids(&mut app), ["B"], "a sort keeps the order");
        app.on_key(char_key('g'));
        assert_eq!(cancel_ids(&mut app), ["C"], "AMO REQ RECEIVED sorts first");

        app.on_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
        assert_eq!(cancel_ids(&mut app), ["C", "A", "B"]);
        assert!(!app.is_order_marked_in(PaneId::OrdersBook, "A"));
        assert_eq!(app.orders_order_in(PaneId::OrdersBook).len(), 6);
    }

    #[tokio::test]
    async fn trading_details_and_modify_act_on_the_listed_row() {
        let server = httpmock::MockServer::start_async().await;
        let (mut app, _events) = mock_app(&server);
        app.instruments = Some(Arc::new(InstrumentStore::new(vec![master_inst(
            "NSE", "NSE", "SYMB", 408_065,
        )])));
        app.set_workspace(Preset::Trading);
        app.focus_pane_for_test(PaneId::TradingOrders);
        app.on_data(DataEvent::Orders(Ok(mixed_orders())));
        app.on_key(char_key('j'));

        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let Some(Modal::OrderDetail(detail)) = app.modals.pop() else {
            panic!("Enter opens the order detail");
        };
        assert_eq!(detail.order.order_id, "B");

        app.on_key(char_key('m'));
        let Some(Modal::Ticket(ticket)) = app.modals.pop() else {
            panic!("m opens the ticket");
        };
        assert_eq!(ticket.tradingsymbol, "SYMB");
    }

    #[test]
    fn a_completed_selection_does_not_pass_x_to_the_next_order() {
        let mut orders = mixed_orders();
        let mut app = trading_orders_app(orders.clone());
        app.on_key(char_key('j'));
        assert_eq!(cancel_ids(&mut app), ["B"]);

        orders[2].status = "COMPLETE".into();
        app.on_data(DataEvent::Orders(Ok(orders.clone())));
        assert_eq!(cancel_ids(&mut app), [""; 0]);
        assert_eq!(
            app.toasts().back().expect("a refusal").text,
            "the selected order left this list, select another"
        );
        let refusals = app.toasts().len();
        app.on_key(char_key(' '));
        assert_eq!(app.toasts().len(), refusals + 1, "Space says so too");
        assert_eq!(
            app.toasts().back().expect("a refusal").text,
            "the selected order left this list, select another"
        );
        let text = screen(&app, W, H);
        assert!(text.contains("> Open orders (2)"), "{text}");
        assert!(!text.contains('▶'), "no row looks selected:\n{text}");

        app.on_key(char_key('k'));
        assert_eq!(cancel_ids(&mut app), ["C"], "a chosen row works again");

        for order in &mut orders {
            order.status = "COMPLETE".into();
        }
        app.on_data(DataEvent::Orders(Ok(orders)));
        let text = screen(&app, W, H);
        assert!(text.contains("No open orders"), "{text}");
        assert_eq!(cancel_ids(&mut app), [""; 0]);
    }

    #[tokio::test]
    async fn an_order_placed_after_the_list_empties_is_selected_with_its_chart() {
        let server = httpmock::MockServer::start_async().await;
        let (mut app, _events) = mock_app(&server);
        app.set_workspace(Preset::Trading);
        app.focus_pane_for_test(PaneId::TradingOrders);
        let mut first = sample_order("OPEN");
        first.order_id = "FIRST".into();
        app.on_data(DataEvent::Orders(Ok(vec![first.clone()])));
        app.on_key(char_key('c'));

        first.status = "COMPLETE".into();
        app.on_data(DataEvent::Orders(Ok(vec![first.clone()])));
        let text = screen(&app, W, H);
        assert!(text.contains("No open orders"), "{text}");
        assert!(text.contains("Chart unavailable for this row"), "{text}");

        let mut second = sample_order("OPEN");
        second.order_id = "SECOND".into();
        second.tradingsymbol = "TCS".into();
        app.on_data(DataEvent::Orders(Ok(vec![first, second])));
        let text = screen(&app, W, H);
        assert!(text.contains("NSE:TCS · 5m · Esc:close"), "{text}");
        assert_eq!(cancel_ids(&mut app), ["SECOND"]);
    }

    #[test]
    fn marks_still_cancel_after_the_selected_order_completes() {
        let mut orders = mixed_orders();
        let mut app = trading_orders_app(orders.clone());
        app.on_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
        orders[4].status = "COMPLETE".into();
        app.on_data(DataEvent::Orders(Ok(orders)));
        assert_eq!(cancel_ids(&mut app), ["B", "A"]);
    }

    #[test]
    fn marked_orders_build_one_confirm_with_all_targets() {
        let mut app = test_app();
        let mut older = sample_order("OPEN");
        older.order_id = "OID1".into();
        older.order_timestamp = "2024-01-01T09:15:00".parse().expect("timestamp");
        older.tradingsymbol = "ZZZ".into();
        let mut closed = sample_order("COMPLETE");
        closed.order_id = "OID2".into();
        let mut newer = sample_order("OPEN");
        newer.order_id = "OID3".into();
        newer.order_timestamp = "2024-01-01T09:16:00".parse().expect("timestamp");
        newer.tradingsymbol = "AAA".into();
        app.orders = Some(vec![older, closed, newer]);
        app.set_pane(PaneId::OrdersBook);

        app.key_pane(
            PaneId::OrdersBook,
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL),
        );
        app.key_pane(PaneId::OrdersBook, char_key('x'));

        let Some(Modal::Confirm(confirm)) = app.modals.last() else {
            panic!("marked cancellation must open one confirm");
        };
        assert_eq!(confirm.title, "Cancel 2 orders");
        assert_eq!(confirm.lines[0], ("Orders".to_string(), "2".to_string()));
        assert_eq!(
            confirm.lines[1..].to_vec(),
            vec![
                ("Order".to_string(), "OID3 · NSE:AAA".to_string()),
                ("Order".to_string(), "OID1 · NSE:ZZZ".to_string()),
            ]
        );
        let PendingAction::CancelOrders { targets } = &confirm.action else {
            panic!("expected aggregate cancel action");
        };
        assert_eq!(
            targets,
            &[
                data::CancelOrderTarget {
                    parent_order_id: None,
                    variety: "regular".to_string(),
                    order_id: "OID3".to_string(),
                },
                data::CancelOrderTarget {
                    parent_order_id: None,
                    variety: "regular".to_string(),
                    order_id: "OID1".to_string(),
                },
            ]
        );
    }

    #[test]
    fn batch_cancel_confirmation_caps_preview_but_keeps_every_target() {
        let mut app = test_app();
        app.set_pane(PaneId::OrdersBook);
        app.orders = Some(
            (0..10)
                .map(|index| {
                    let mut order = sample_order("OPEN");
                    order.order_id = format!("OID{index}");
                    order
                })
                .collect(),
        );
        app.key_pane(
            PaneId::OrdersBook,
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL),
        );
        app.key_pane(PaneId::OrdersBook, char_key('x'));

        let Some(Modal::Confirm(confirm)) = app.modals.last() else {
            panic!("batch cancellation must open one confirm");
        };
        assert_eq!(confirm.lines.len(), 8);
        assert_eq!(
            confirm.lines.last(),
            Some(&("More".to_string(), "… and 4 more".to_string()))
        );
        let PendingAction::CancelOrders { targets } = &confirm.action else {
            panic!("expected aggregate cancel action");
        };
        assert_eq!(targets.len(), 10);
    }
}
