use super::marketwatch;
use super::{App, ToastLevel};
use crate::tui::data;
use crate::tui::marketwatch::Mutation;
use crate::tui::ticket::{ConfirmEffect, PendingAction};

impl App {
    pub(in crate::tui::app) fn trading_disabled(&mut self) -> bool {
        if self.pending_action {
            self.toast(ToastLevel::Info, "an order action is in flight");
            return true;
        }
        self.auth_expired()
    }

    pub(in crate::tui::app) fn auth_expired(&mut self) -> bool {
        if let Some(reason) = &self.ws_fatal {
            let message = if reason == super::SESSION_EXPIRED || reason == "TokenException" {
                "auth expired, run `kite auth login`".to_string()
            } else {
                reason.clone()
            };
            self.toast(ToastLevel::Error, message);
            return true;
        }
        false
    }

    /// Counts a change sent to the account until its result arrives, so that the
    /// session can wait for it.
    pub(in crate::tui::app) fn begin_write(&mut self) {
        self.writes_in_flight += 1;
    }

    pub fn has_writes_in_flight(&self) -> bool {
        self.writes_in_flight > 0
    }

    pub(in crate::tui::app) fn dispatch(
        &mut self,
        action: PendingAction,
    ) -> Result<(), PendingAction> {
        if action.effect() == ConfirmEffect::KiteRequest {
            if self.trading_disabled() {
                return Err(action);
            }
            self.pending_action = true;
            // `send_mutation` counts a watchlist change, and an authorisation
            // changes nothing until it is finished in the browser.
            if !matches!(
                action,
                PendingAction::DeleteWatchlist { .. } | PendingAction::AuthoriseHoldings
            ) {
                self.begin_write();
            }
        }
        let client = self.client.clone();
        let tx = self.events_tx.clone();
        match action {
            PendingAction::SetAlertStatus {
                uuid,
                label,
                status,
                alert_type,
            } => {
                self.alert_writes.sent(uuid.clone());
                data::spawn_set_alert_status(client, tx, uuid, label, status, alert_type, true);
            }
            PendingAction::Logout => self.should_logout = true,
            PendingAction::DiscardAlertDraft => {
                self.modals.pop();
            }
            PendingAction::DeleteNote { id, label } => self.delete_note(id, &label),
            PendingAction::DeleteWorkspace { slot, name } => self.delete_workspace(slot, &name),
            PendingAction::DeleteWatchlist { watch, name } => self.send_mutation(
                Mutation::Delete {
                    watch: marketwatch::WatchId::from(watch.as_str()),
                    name,
                },
                marketwatch::Origin::Command,
            ),
            PendingAction::Place { variety, params } => {
                data::spawn_place_order(client, tx, variety, *params);
            }
            PendingAction::ConvertPosition { form } => {
                data::spawn_convert_position(client, tx, form);
            }
            PendingAction::AuthoriseHoldings => {
                data::spawn_authorise_holdings(client, tx);
            }
            PendingAction::Modify {
                variety,
                order_id,
                parent_order_id,
                params,
            } => {
                self.order_writes.sent(order_id.clone());
                data::spawn_modify_order(client, tx, variety, order_id, parent_order_id, *params);
            }
            PendingAction::CancelOrders { targets } => {
                data::spawn_cancel_orders(client, tx, targets);
            }
            PendingAction::DeleteGtt { trigger_id } => {
                data::spawn_delete_gtt(client, tx, trigger_id);
            }
            PendingAction::DeleteGtts { trigger_ids } => {
                data::spawn_delete_gtts(client, tx, trigger_ids);
            }
            PendingAction::PlaceGtt { params } => data::spawn_place_gtt(client, tx, *params),
            PendingAction::ModifyGtt { trigger_id, params } => {
                self.gtt_writes.sent(trigger_id);
                data::spawn_modify_gtt(client, tx, trigger_id, *params);
            }
            PendingAction::DeleteAlert { uuid, label } => {
                data::spawn_delete_alert(client, tx, uuid, label);
            }
            PendingAction::DeleteAlerts { uuids } => data::spawn_delete_alerts(client, tx, uuids),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{char_key, mock_app, server_alert};
    use super::super::{App, PaneId};
    use crate::tui::data::CancelOrderTarget;
    use crate::tui::event::AppEvent;
    use crate::tui::marketwatch::{Mutation, WatchId};
    use crate::tui::ticket::PendingAction;
    use kiteconnect::{
        AlertStatus, AlertType, Exchange, GttParams, GttTrigger, GttTriggerParams, OrderParams,
        TransactionType, Variety,
    };
    use std::time::Duration;

    fn gtt() -> GttParams {
        let leg = GttTriggerParams::new(90.0, 90.0, 1);
        GttParams::new(
            "INFY",
            Exchange::Nse,
            100.0,
            TransactionType::Sell,
            GttTrigger::Single(leg),
        )
    }

    fn confirmed_actions() -> Vec<PendingAction> {
        let order = || Box::new(OrderParams::new().quantity(1));
        vec![
            PendingAction::Place {
                variety: Variety::Regular,
                params: order(),
            },
            PendingAction::Modify {
                variety: Variety::Regular,
                order_id: "1".into(),
                parent_order_id: None,
                params: order(),
            },
            PendingAction::CancelOrders {
                targets: vec![CancelOrderTarget {
                    parent_order_id: None,
                    variety: "regular".into(),
                    order_id: "1".into(),
                }],
            },
            PendingAction::ConvertPosition { form: Vec::new() },
            PendingAction::PlaceGtt {
                params: Box::new(gtt()),
            },
            PendingAction::ModifyGtt {
                trigger_id: 1,
                params: Box::new(gtt()),
            },
            PendingAction::DeleteGtt { trigger_id: 1 },
            PendingAction::DeleteGtts {
                trigger_ids: vec![1, 2],
            },
            PendingAction::SetAlertStatus {
                uuid: "U".into(),
                label: "INFY".into(),
                status: AlertStatus::Enabled,
                alert_type: AlertType::Ato,
            },
            PendingAction::DeleteAlert {
                uuid: "U".into(),
                label: "INFY".into(),
            },
            PendingAction::DeleteAlerts {
                uuids: vec!["U".into()],
            },
            PendingAction::DeleteWatchlist {
                watch: "W1".into(),
                name: "default".into(),
            },
        ]
    }

    /// Leaving the session waits for the changes it counted and shows their
    /// results. One that is not counted is lost, and one whose result is not
    /// known would keep the session waiting.
    async fn assert_waited_for(name: &str, start: impl FnOnce(&mut App)) {
        let server = httpmock::MockServer::start_async().await;
        server
            .mock_async(|_, then| {
                then.status(200).json_body(serde_json::json!({
                    "status": "success",
                    "data": { "order_id": "1", "trigger_id": 1 },
                }));
            })
            .await;
        let (mut app, mut events) = mock_app(&server);
        app.watch.test_set_reachable();

        start(&mut app);
        assert!(app.has_writes_in_flight(), "{name}: not counted");

        let result = async {
            loop {
                match events.recv().await.expect("the event channel is open") {
                    AppEvent::Data(event) if event.is_write_result() => break event,
                    _ => {}
                }
            }
        };
        let event = tokio::time::timeout(Duration::from_secs(5), result)
            .await
            .unwrap_or_else(|_| panic!("{name}: no event counts as its result"));
        app.on_event(AppEvent::Data(event));
        assert!(!app.has_writes_in_flight(), "{name}: still counted");
        assert_eq!(app.take_unread_results().len(), 1, "{name}: no message");
        assert!(app.take_unread_results().is_empty(), "{name}: shown twice");
    }

    #[tokio::test]
    async fn the_session_waits_for_every_confirmed_action() {
        for action in confirmed_actions() {
            let name = format!("{action:?}");
            assert_waited_for(&name, |app| assert!(app.dispatch(action).is_ok())).await;
        }
    }

    #[tokio::test]
    async fn the_session_waits_for_changes_that_need_no_review() {
        assert_waited_for("alert toggle", |app| {
            app.set_alerts(vec![server_alert("INFY", "NSE", ">=", 100.0)]);
            app.show_pane(PaneId::OrdersAlerts);
            app.on_key(char_key('r'));
        })
        .await;
        assert_waited_for("watchlist rename", |app| {
            app.send_mutation(
                Mutation::Rename {
                    watch: WatchId::from("W1"),
                    name: "new".into(),
                },
                super::marketwatch::Origin::Command,
            );
        })
        .await;
    }
}
