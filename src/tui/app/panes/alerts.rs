use super::super::modals::cancellation::batch_review_lines;
use super::super::{App, Modal, ToastLevel};
use crate::tui::alerts::AtoReview;
use crate::tui::data::{self, Alert};
use crate::tui::ticket::{ConfirmState, PendingAction};
use crossterm::event::{KeyCode, KeyEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlertsSort {
    #[default]
    Name,
    Symbol,
    Status,

    Fired,
    Created,
}

impl AlertsSort {
    pub const ALL: [Self; 5] = [
        Self::Name,
        Self::Symbol,
        Self::Status,
        Self::Fired,
        Self::Created,
    ];

    pub(in crate::tui::app) fn next(self) -> Self {
        match self {
            AlertsSort::Name => AlertsSort::Symbol,
            AlertsSort::Symbol => AlertsSort::Status,
            AlertsSort::Status => AlertsSort::Fired,
            AlertsSort::Fired => AlertsSort::Created,
            AlertsSort::Created => AlertsSort::Name,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AlertsSort::Name => "name ▲",
            AlertsSort::Symbol => "symbol ▲",
            AlertsSort::Status => "status ▲",
            AlertsSort::Fired => "triggered ▼",
            AlertsSort::Created => "created ▼",
        }
    }
}

pub(in crate::tui::app) fn alert_key(alert: &Alert) -> String {
    alert.uuid.clone()
}

pub fn alerts_order(alerts: &[Alert], mode: AlertsSort) -> Vec<usize> {
    let mut order: Vec<usize> = (0..alerts.len()).collect();
    match mode {
        AlertsSort::Name => order.sort_by_cached_key(|&i| alerts[i].name.to_lowercase()),

        AlertsSort::Symbol => {
            order.sort_by_cached_key(|&i| alerts[i].lhs_tradingsymbol.to_lowercase());
        }
        AlertsSort::Status => order.sort_by(|&a, &b| alerts[a].status.cmp(&alerts[b].status)),
        AlertsSort::Fired => {
            order.sort_by(|&a, &b| alerts[b].alert_count.cmp(&alerts[a].alert_count));
        }

        AlertsSort::Created => {
            order.sort_by(|&a, &b| alerts[b].created_at.cmp(&alerts[a].created_at));
        }
    }
    order
}

impl App {
    pub fn alerts_display_order(&self) -> Vec<usize> {
        let Some(alerts) = self.alerts.as_deref() else {
            return Vec::new();
        };
        self.books
            .alerts
            .cached_order(self.alerts_gen, |sort| alerts_order(alerts, sort))
    }

    pub(in crate::tui::app) fn toggle_all_alert_marks(&mut self) {
        let uuids = self.alert_list().iter().map(alert_key).collect();
        self.books.alert_marks.toggle_all(uuids);
    }

    pub fn is_alert_marked(&self, uuid: &str) -> bool {
        self.books.alert_marks.contains(uuid)
    }

    /// The marked alerts in the order the pane lists them.
    pub(in crate::tui::app) fn marked_alerts(&self) -> Vec<Alert> {
        let alerts = self.alert_list();
        self.alerts_display_order()
            .into_iter()
            .filter_map(|index| alerts.get(index))
            .filter(|alert| self.is_alert_marked(&alert.uuid))
            .cloned()
            .collect()
    }

    fn open_alert_delete_confirm(&mut self, alert: &Alert) {
        if self.trading_disabled() {
            return;
        }
        let (uuid, label) = (alert.uuid.clone(), data::alert_label(alert));
        self.modals
            .push(Modal::Confirm(Box::new(ConfirmState::plain(
                "Delete alert".to_string(),
                vec![
                    ("Alert".to_string(), label.clone()),
                    ("Uuid".to_string(), uuid.clone()),
                ],
                PendingAction::DeleteAlert { uuid, label },
            ))));
    }

    fn open_alerts_delete_confirm(&mut self) {
        let alerts = self.marked_alerts();
        if alerts.is_empty() {
            return;
        }
        let lines = batch_review_lines(
            "Alerts",
            "Alert",
            alerts
                .iter()
                .map(|alert| format!("{} · {}", alert.name, data::alert_label(alert))),
        );
        let noun = if alerts.len() == 1 { "alert" } else { "alerts" };
        self.modals
            .push(Modal::Confirm(Box::new(ConfirmState::plain(
                format!("Delete {} {noun}", alerts.len()),
                lines,
                PendingAction::DeleteAlerts {
                    uuids: alerts.into_iter().map(|alert| alert.uuid).collect(),
                },
            ))));
    }

    pub fn alerts_display_row(&self, display: &[usize]) -> usize {
        let alerts = self.alert_list();
        self.books
            .alerts
            .display_row(display, |i| alerts.get(i).map(alert_key))
    }

    /// Says so while the alert on screen is older than the last change to it.
    pub(in crate::tui::app) fn alert_is_changing(&mut self, alert: &data::Alert) -> bool {
        let changing = self.alert_writes.contains(&alert.uuid);
        if changing {
            self.toast_still_changing("alert");
        }
        changing
    }

    /// Enabling an ATO alert arms live orders, so it shows them first.
    fn open_ato_enable_confirm(&mut self, alert: &data::Alert) {
        if let Err(reason) = self.saved_condition_waits(alert) {
            self.toast(ToastLevel::Error, reason);
            return;
        }
        match ato_enable_confirm(alert) {
            Ok(confirm) => self.modals.push(Modal::Confirm(Box::new(confirm))),
            Err(reason) => self.toast(ToastLevel::Error, reason),
        }
    }

    /// Whether `shown` still says what enabling the alert will arm. If a refresh
    /// changed the alert, the new version opens for another look.
    pub(in crate::tui::app) fn ato_confirm_is_current(
        &mut self,
        uuid: &str,
        shown: &[(String, String)],
    ) -> bool {
        let Some(alert) = self
            .alert_list()
            .iter()
            .find(|alert| alert.uuid == uuid)
            .cloned()
        else {
            self.toast(ToastLevel::Error, "this alert is no longer on your account");
            return false;
        };
        if ato_enable_confirm(&alert).is_ok_and(|confirm| confirm.lines == shown) {
            return match self.saved_condition_waits(&alert) {
                Ok(()) => true,
                Err(reason) => {
                    self.toast(ToastLevel::Error, reason);
                    false
                }
            };
        }
        self.toast(
            ToastLevel::Error,
            "this alert changed; check its orders again",
        );
        self.open_ato_enable_confirm(&alert);
        false
    }

    pub(in crate::tui::app) fn key_alerts(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => self.alert_history = None,
            KeyCode::PageUp | KeyCode::PageDown => {
                if let Some(history) = &self.alert_history {
                    history.view.scroll_key(key.code);
                }
            }

            KeyCode::Char('R') => {
                data::spawn_refresh_alerts(
                    self.client.clone(),
                    self.events_tx.clone(),
                    self.alert_fetch_requests.clone(),
                );
                self.toast(ToastLevel::Info, "refreshing…");
            }
            KeyCode::Char('a') => self.open_new_alert_search(),
            KeyCode::Char(' ') => {
                if let Some(uuid) = self.selected_alert().map(alert_key) {
                    self.books.alert_marks.toggle(uuid);
                }
            }
            KeyCode::Char('d') if !self.books.alert_marks.is_empty() => {
                if !self.trading_disabled() {
                    self.open_alerts_delete_confirm();
                }
            }
            KeyCode::Enter | KeyCode::Char('d' | 'r' | 'e') => {
                let Some(alert) = self.selected_alert().cloned() else {
                    return;
                };
                match key.code {
                    KeyCode::Enter => self.open_alert_history(&alert),
                    KeyCode::Char('d') => self.open_alert_delete_confirm(&alert),
                    KeyCode::Char('r') => {
                        if self.alert_is_changing(&alert) {
                            return;
                        }
                        let status = if data::alert_is_enabled(&alert) {
                            kiteconnect::AlertStatus::Disabled
                        } else {
                            kiteconnect::AlertStatus::Enabled
                        };
                        if data::alert_is_ato(&alert) && status == kiteconnect::AlertStatus::Enabled
                        {
                            self.open_ato_enable_confirm(&alert);
                        } else {
                            self.alert_writes.sent(alert.uuid.clone());
                            self.begin_write();
                            data::spawn_set_alert_status(
                                self.client.clone(),
                                self.events_tx.clone(),
                                alert.uuid.clone(),
                                data::alert_label(&alert),
                                status,
                                data::alert_wire_type(&alert),
                                false,
                            );
                        }
                    }
                    KeyCode::Char('e') => self.open_alert_edit(&alert),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

fn ato_enable_confirm(alert: &data::Alert) -> Result<ConfirmState, &'static str> {
    let review = AtoReview::new(alert)?;
    let mut lines = vec![("Condition".to_string(), review.condition)];
    // The value wraps. A contract's name does not fit as a label.
    lines.extend(
        review
            .orders
            .into_iter()
            .enumerate()
            .map(|(index, order)| (format!("Order {}", index + 1), order)),
    );
    Ok(ConfirmState::plain(
        format!("Enable ATO alert: {}", alert.name),
        lines,
        PendingAction::SetAlertStatus {
            uuid: alert.uuid.clone(),
            label: data::alert_label(alert),
            status: kiteconnect::AlertStatus::Enabled,
            alert_type: alert.alert_type,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::super::super::test_support::{
        H, W, ato_alert, char_key, listed_app, open_and_review, render, screen, server_alert,
        test_app,
    };
    use super::super::super::{AlertsSort, App, Modal};
    use super::alerts_order;
    use crate::tui::data::alert_status_request;
    use crate::tui::data::{Alert, DataEvent};
    use crate::tui::ticket::{ConfirmState, PendingAction};
    use crate::tui::workspace::PaneId;
    use kiteconnect::{AlertStatus, AlertType};

    #[test]
    fn enabling_an_ato_alert_shows_orders_the_form_cannot_edit() {
        let mut app = test_app();
        app.set_pane(PaneId::OrdersAlerts);
        let mut alert = ato_alert();
        alert.status = AlertStatus::Disabled;
        let mut order = super::super::super::test_support::basket_item(2, "INFY", 20_000);
        order.params = serde_json::json!({
            "variety": "regular", "transaction_type": "BUY", "product": "MTF",
            "order_type": "LIMIT", "quantity": 10, "price": 1400, "trigger_price": 0,
            "validity": "DAY", "validity_ttl": 0, "disclosed_quantity": 2,
            "gtt": {"target": 5, "stoploss": 0}, "tags": []
        });
        alert.basket.as_mut().unwrap().items.push(order);
        app.set_alerts(vec![alert]);
        app.on_key(char_key('r'));
        let Some(Modal::Confirm(review)) = app.modals.last() else {
            panic!("enabling asks first");
        };
        assert_eq!(
            review.lines[0],
            (
                "Condition".to_string(),
                "NSE:GOLDBEES Last price >= 110".to_string()
            )
        );
        assert_eq!(
            review.lines.last().unwrap(),
            &(
                "Order 2".to_string(),
                "NSE:INFY BUY 10 MTF LIMIT @ 1400 disclosed quantity 2 gtt target 5% DAY"
                    .to_string()
            )
        );
    }

    #[test]
    fn an_ato_confirmation_tells_two_strikes_apart_and_needs_the_details() {
        let mut app = test_app();
        app.set_pane(PaneId::OrdersAlerts);
        let mut alert = ato_alert();
        alert.status = AlertStatus::Disabled;
        let items = &mut alert.basket.as_mut().unwrap().items;
        for symbol in ["NIFTY27JAN24000CE", "NIFTY27JAN24000PE"] {
            let mut order = super::super::super::test_support::basket_item(2, symbol, 20_000);
            order.exchange = "NFO".into();
            items.push(order);
        }
        app.set_alerts(vec![alert.clone()]);
        app.on_key(char_key('r'));
        let text = screen(&app, 120, 30);
        assert!(text.contains("NFO:NIFTY27JAN24000CE"), "{text}");
        assert!(text.contains("NFO:NIFTY27JAN24000PE"), "{text}");
        app.modals.clear();

        let items = &mut alert.basket.as_mut().unwrap().items;
        items[1].params = serde_json::Value::Null;
        app.set_alerts(vec![alert]);
        app.on_key(char_key('r'));
        assert!(app.modals.is_empty(), "an unknown order can be enabled");
        assert!(
            app.toasts()
                .back()
                .unwrap()
                .text
                .contains("without its details")
        );
    }

    #[test]
    fn an_ato_alert_with_missing_orders_or_details_is_not_enabled() {
        type Edit = fn(&mut serde_json::Map<String, serde_json::Value>);
        let edits: [Edit; 7] = [
            |order| {
                order.insert("validity".into(), "TTL".into());
                order.insert("validity_ttl".into(), serde_json::json!({}));
            },
            |order| drop(order.remove("validity")),
            |order| drop(order.insert("validity".into(), "TTL".into())),
            |order| drop(order.remove("quantity")),
            |order| drop(order.remove("price")),
            |order| order.retain(|key, _| key == "transaction_type"),
            |order| drop(order.insert("order_type".into(), "SL".into())),
        ];
        let mut alert = ato_alert();
        alert.status = AlertStatus::Disabled;
        for (index, edit) in edits.into_iter().enumerate() {
            let mut alert = alert.clone();
            let item = &mut alert.basket.as_mut().unwrap().items[0];
            edit(item.params.as_object_mut().unwrap());
            assert!(super::ato_enable_confirm(&alert).is_err(), "edit {index}");
        }
        assert!(super::ato_enable_confirm(&alert).is_ok());
        let mut unnamed = alert.clone();
        unnamed.basket.as_mut().unwrap().items[0].tradingsymbol = String::new();
        assert!(super::ato_enable_confirm(&unnamed).is_err(), "no symbol");
        alert.basket.as_mut().unwrap().items.clear();
        assert!(super::ato_enable_confirm(&alert).is_err(), "no orders");
    }

    #[tokio::test]
    async fn an_ato_alert_that_changes_under_its_confirmation_is_shown_again() {
        let mut app = test_app();
        app.set_pane(PaneId::OrdersAlerts);
        let mut alert = ato_alert();
        alert.status = AlertStatus::Disabled;
        app.set_alerts(vec![alert.clone()]);
        app.on_key(char_key('r'));
        render(&app, W, H);
        let item = &mut alert.basket.as_mut().unwrap().items[0];
        item.params["transaction_type"] = "SELL".into();
        app.set_alerts(vec![alert.clone()]);

        app.on_key(char_key('y'));
        assert!(app.alert_writes.is_empty(), "sent unseen");
        assert!(screen(&app, W, H).contains("SELL 10 CNC"));
        app.on_key(char_key('y'));
        assert!(app.alert_writes.contains(&alert.uuid));
        assert!(app.modals.is_empty());
    }

    /// The condition is GOLDBEES >= 110.
    #[tokio::test]
    async fn an_ato_alert_that_would_fire_at_once_is_not_enabled() {
        use super::super::super::test_support::{ltp_tick, master_inst};
        use kiteconnect::ticker::TickerEvent;
        let mut app = test_app();
        app.instruments = Some(std::sync::Arc::new(
            crate::tui::instruments::InstrumentStore::new(vec![master_inst(
                "NSE", "NSE", "GOLDBEES", 7,
            )]),
        ));
        app.set_pane(PaneId::OrdersAlerts);
        let mut alert = ato_alert();
        alert.status = AlertStatus::Disabled;
        app.set_alerts(vec![alert.clone()]);
        app.on_ws(TickerEvent::Connected);
        let price = |app: &mut App, price| {
            app.on_ws(TickerEvent::Ticks(vec![ltp_tick(7, price)]));
        };
        let refused = |app: &App| {
            let text = &app.toasts().back().expect("a message").text;
            assert!(text.contains("already true"), "{text}");
            assert!(app.alert_writes.is_empty(), "sent");
            assert!(app.modals.is_empty());
        };

        price(&mut app, 110.0);
        app.on_key(char_key('r'));
        refused(&app);

        price(&mut app, 109.0);
        app.on_key(char_key('r'));
        render(&app, W, H);
        price(&mut app, 111.0);
        app.on_key(char_key('y'));
        refused(&app);

        // The price from before a reconnect says nothing about now.
        app.on_ws(TickerEvent::Connected);
        app.on_key(char_key('r'));
        assert!(matches!(app.modals.pop(), Some(Modal::Confirm(_))));

        // GOLDBEES last price >= its high.
        let mut against = alert.clone();
        against.rhs_type = "instrument".into();
        against.rhs_exchange = Some("NSE".into());
        against.rhs_tradingsymbol = Some("GOLDBEES".into());
        against.rhs_attribute = Some("HighPrice".into());
        app.set_alerts(vec![against]);
        let mut tick = ltp_tick(7, 109.0);
        tick.high = Some(109.0);
        tick.close = Some(108.0);
        app.on_ws(TickerEvent::Ticks(vec![tick]));
        app.on_key(char_key('r'));
        refused(&app);

        // A tick with only a price leaves an older high and quantity behind.
        let mut no_buyers = alert.clone();
        no_buyers.lhs_attribute = "TotalBuyQuantity".into();
        no_buyers.operator = "==".into();
        no_buyers.rhs_constant = 0.0;
        app.set_alerts(vec![no_buyers]);
        let mut tick = ltp_tick(7, 109.0);
        tick.close = Some(108.0);
        tick.buy_quantity = Some(0);
        app.on_ws(TickerEvent::Ticks(vec![tick]));
        app.on_key(char_key('r'));
        refused(&app);
        app.on_ws(TickerEvent::Connected);
        price(&mut app, 109.0);
        app.on_key(char_key('r'));
        assert!(matches!(app.modals.pop(), Some(Modal::Confirm(_))));
        app.set_alerts(vec![alert.clone()]);

        price(&mut app, 109.0);
        app.on_key(char_key('r'));
        render(&app, W, H);
        app.on_key(char_key('y'));
        assert!(app.alert_writes.contains(&alert.uuid));
    }

    #[test]
    fn the_status_toggle_states_the_alerts_type() {
        let mut app = test_app();
        app.set_alerts(vec![server_alert("INFY", "NSE", ">=", 110.0), {
            let mut row = ato_alert();
            row.status =
                serde_json::from_value(serde_json::json!(AlertStatus::Disabled)).expect("status");
            row
        }]);
        assert_eq!(
            crate::tui::data::alert_wire_type(&app.alert_list()[0]),
            AlertType::Simple
        );
        assert_eq!(
            crate::tui::data::alert_wire_type(&app.alert_list()[1]),
            AlertType::Ato
        );
        let request = alert_status_request(
            "uuid",
            AlertStatus::Enabled,
            crate::tui::data::alert_wire_type(&app.alert_list()[1]),
        );
        assert_eq!(request.path(), "/alerts/uuid");
        let kiteconnect::Body::Form(form) = request.body() else {
            panic!("a status write is a form");
        };
        assert_eq!(
            form,
            &[
                ("status".to_string(), "enabled".to_string()),
                ("type".to_string(), "ato".to_string()),
            ],
            "re-arming a triggered ATO must not be read as making it simple"
        );

        let request = alert_status_request(
            "uuid",
            AlertStatus::Disabled,
            crate::tui::data::alert_wire_type(&app.alert_list()[0]),
        );
        let kiteconnect::Body::Form(form) = request.body() else {
            panic!("a status write is a form");
        };
        assert_eq!(
            form,
            &[
                ("status".to_string(), "disabled".to_string()),
                ("type".to_string(), "simple".to_string()),
            ]
        );
    }

    #[test]
    fn deleting_from_the_alerts_pane_confirms_first_and_backs_out_to_the_pane() {
        let mut app = test_app();
        app.set_alerts(vec![server_alert("INFY", "NSE", ">=", 110.0)]);
        app.set_pane(PaneId::OrdersAlerts);

        app.on_key(char_key('d'));
        let Some(Modal::Confirm(confirm)) = app.modals.last() else {
            panic!("d must ask before deleting an account-side alert");
        };
        let crate::tui::ticket::PendingAction::DeleteAlert { uuid, .. } = &confirm.action else {
            panic!("expected a DeleteAlert confirmation");
        };
        assert_eq!(uuid, &app.alert_list()[0].uuid);

        app.on_key(char_key('n'));
        assert!(app.modals.is_empty(), "backing out must close the confirm");
        assert_eq!(
            app.focused_pane(),
            PaneId::OrdersAlerts,
            "backing out must leave the user on the alerts pane"
        );
    }

    #[tokio::test]
    async fn an_alert_delete_cannot_release_an_order_in_flight() {
        let refusals = |app: &App| {
            app.toasts()
                .iter()
                .filter(|toast| toast.text == "an order action is in flight")
                .count()
        };
        let mut app = listed_app();
        open_and_review(&mut app, "NSE", "INFY", 1, |state| {
            state.qty = "10".into();
            state.price = "100".into();
        });
        app.on_key(char_key('y'));
        assert!(app.pending_action, "the order is in flight");

        app.set_alerts(vec![server_alert("INFY", "NSE", ">=", 110.0)]);
        app.set_pane(PaneId::OrdersAlerts);
        app.on_key(char_key('d'));
        assert!(app.modals.is_empty(), "a delete review opened mid-order");
        assert_eq!(refusals(&app), 1);

        let uuid = app.alert_list()[0].uuid.clone();
        app.modals.push(Modal::Confirm(Box::new(ConfirmState::plain(
            "Delete alert".to_string(),
            Vec::new(),
            PendingAction::DeleteAlert {
                uuid,
                label: "INFY".to_string(),
            },
        ))));
        render(&app, W, H);
        app.on_key(char_key('y'));
        assert_eq!(refusals(&app), 2, "dispatch sent a second request");
        assert!(app.pending_action, "the order still holds the interlock");

        app.on_data(DataEvent::OrderPlaced(Err("rejected".to_string())));
        assert!(!app.pending_action, "the order's reply releases it");

        app.on_key(char_key('n'));
        assert!(app.modals.is_empty());
        app.on_key(char_key('d'));
        assert!(matches!(app.modals.last(), Some(Modal::Confirm(_))));
    }

    #[test]
    fn alerts_view_keys_act_on_the_row_the_sort_actually_drew() {
        let mut app = test_app();
        app.set_alerts(vec![
            {
                let mut row = server_alert("ZEEL", "NSE", ">=", 300.0);
                row.name = "zebra".into();
                row
            },
            {
                let mut row = server_alert("INFY", "NSE", ">=", 110.0);
                row.name = "apple".into();
                row
            },
        ]);
        app.set_pane(PaneId::OrdersAlerts);

        assert_eq!(app.alerts_display_order(), vec![1, 0]);
        assert_eq!(app.selected_alert().expect("row 0").name, "apple");

        app.on_key(char_key('d'));
        let Some(Modal::Confirm(confirm)) = app.modals.last() else {
            panic!("expected a delete confirmation");
        };
        let crate::tui::ticket::PendingAction::DeleteAlert { uuid, .. } = &confirm.action else {
            panic!("expected a DeleteAlert confirmation");
        };
        assert_eq!(
            uuid,
            &app.alert_list()[1].uuid,
            "d deleted an alert other than the highlighted row"
        );
    }

    #[test]
    fn alerts_sort_cycles_every_key_and_returns_to_the_start() {
        let mut app = test_app();
        app.set_alerts(vec![server_alert("INFY", "NSE", ">=", 110.0)]);
        app.set_pane(PaneId::OrdersAlerts);

        let mut seen = vec![app.books.alerts.sort()];
        for _ in 0..4 {
            app.on_key(char_key('S'));
            seen.push(app.books.alerts.sort());
        }
        assert_eq!(
            seen,
            vec![
                AlertsSort::Name,
                AlertsSort::Symbol,
                AlertsSort::Status,
                AlertsSort::Fired,
                AlertsSort::Created,
            ]
        );

        app.on_key(char_key('S'));
        assert_eq!(app.books.alerts.sort(), AlertsSort::Name);

        let mut labels: Vec<&str> = seen.iter().map(|mode| mode.label()).collect();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), 5);
    }

    #[test]
    fn alerts_order_sorts_by_every_key() {
        let alerts = vec![
            {
                let mut row = server_alert("ZEEL", "NSE", ">=", 300.0);
                row.name = "zebra".into();
                row.status = serde_json::from_value(serde_json::json!(AlertStatus::Enabled))
                    .expect("status");
                row.alert_count = 1;
                row.created_at = "2025-01-01T10:00:00".parse().expect("timestamp");
                row
            },
            {
                let mut row = server_alert("INFY", "NSE", ">=", 110.0);
                row.name = "Apple".into();
                row.status = serde_json::from_value(serde_json::json!(AlertStatus::Disabled))
                    .expect("status");
                row.alert_count = 7;
                row.created_at = "2025-03-01T10:00:00".parse().expect("timestamp");
                row
            },
        ];

        assert_eq!(alerts_order(&alerts, AlertsSort::Name), vec![1, 0]);
        assert_eq!(alerts_order(&alerts, AlertsSort::Symbol), vec![1, 0]);

        assert_eq!(alerts_order(&alerts, AlertsSort::Status), vec![1, 0]);
        assert_eq!(alerts_order(&alerts, AlertsSort::Fired), vec![1, 0]);
        assert_eq!(alerts_order(&alerts, AlertsSort::Created), vec![1, 0]);

        let flipped: Vec<Alert> = alerts.iter().rev().cloned().collect();
        for mode in [
            AlertsSort::Name,
            AlertsSort::Symbol,
            AlertsSort::Status,
            AlertsSort::Fired,
            AlertsSort::Created,
        ] {
            assert_eq!(alerts_order(&flipped, mode), vec![0, 1], "{mode:?}");
        }
    }

    fn marking_app() -> App {
        let mut app = test_app();
        app.set_workspace(crate::tui::workspace::Preset::Orders);
        app.focus_pane_for_test(PaneId::OrdersAlerts);
        app.on_data(DataEvent::Alerts {
            sequence: crate::tui::data::AlertListSequence(1),
            result: Ok(vec![
                server_alert("INFY", "NSE", ">=", 1500.0),
                server_alert("SBIN", "NSE", "<=", 700.0),
                server_alert("TCS", "NSE", ">=", 4000.0),
            ]),
        });
        app
    }

    fn ctrl_a() -> crossterm::event::KeyEvent {
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('a'),
            crossterm::event::KeyModifiers::CONTROL,
        )
    }

    #[test]
    fn marked_alerts_are_deleted_in_one_request_after_one_review() {
        let mut app = marking_app();
        app.on_key(char_key(' '));
        app.on_key(char_key('j'));
        app.on_key(char_key('j'));
        app.on_key(char_key(' '));
        app.on_key(char_key('d'));
        let Some(Modal::Confirm(confirm)) = app.modals.pop() else {
            panic!("d with marks reviews the batch");
        };
        assert_eq!(confirm.title, "Delete 2 alerts");
        assert_eq!(
            confirm.lines,
            vec![
                ("Alerts".to_string(), "2".to_string()),
                ("Alert".to_string(), "INFY · NSE:INFY".to_string()),
                ("Alert".to_string(), "TCS · NSE:TCS".to_string()),
            ]
        );
        assert!(matches!(
            confirm.action,
            PendingAction::DeleteAlerts { ref uuids }
                if *uuids == ["uuid-INFY->=-1500", "uuid-TCS->=-4000"]
        ));
    }

    #[test]
    fn ctrl_a_marks_every_alert_and_then_clears_them() {
        let mut app = marking_app();
        app.on_key(ctrl_a());
        assert!(
            app.alert_list()
                .iter()
                .all(|alert| app.is_alert_marked(&alert.uuid))
        );
        assert!(
            app.modals.is_empty(),
            "Ctrl-A must not open the new-alert search"
        );
        app.on_key(ctrl_a());
        assert!(
            !app.alert_list()
                .iter()
                .any(|alert| app.is_alert_marked(&alert.uuid))
        );
        app.on_key(char_key('d'));
        let Some(Modal::Confirm(confirm)) = app.modals.pop() else {
            panic!("d without marks deletes the selected alert");
        };
        assert!(matches!(confirm.action, PendingAction::DeleteAlert { .. }));
    }

    #[test]
    fn an_alert_that_leaves_the_list_leaves_the_batch() {
        let mut app = marking_app();
        app.on_key(ctrl_a());
        app.on_data(DataEvent::Alerts {
            sequence: crate::tui::data::AlertListSequence(2),
            result: Ok(vec![server_alert("TCS", "NSE", ">=", 4000.0)]),
        });
        assert!(!app.is_alert_marked("uuid-INFY->=-1500"));
        assert!(app.is_alert_marked("uuid-TCS->=-4000"));
    }

    #[test]
    fn marked_alerts_are_not_deleted_while_trading_is_disabled() {
        let mut app = marking_app();
        app.on_key(ctrl_a());
        app.ws_fatal = Some("access token expired".to_string());
        app.on_key(char_key('d'));
        assert!(app.modals.is_empty());
    }

    #[test]
    fn the_checkbox_column_appears_once_an_alert_is_marked() {
        let mut app = marking_app();
        let before = screen(&app, W, H);
        assert!(!before.contains("SEL"), "{before}");
        app.on_key(char_key(' '));
        let after = screen(&app, W, H);
        assert!(after.contains("SEL"), "{after}");
        assert!(after.contains("[x]") && after.contains("[ ]"), "{after}");
    }
}
