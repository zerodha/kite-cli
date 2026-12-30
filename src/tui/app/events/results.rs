use super::super::{App, Modal, SESSION_EXPIRED, ToastLevel};
use crate::tui::data::{self, OrderReply};
use crate::tui::ticket::TicketReview;

impl App {
    pub(in crate::tui::app) fn on_order_result(
        &mut self,
        verb: &str,
        result: Result<OrderReply, String>,
    ) {
        self.pending_action = false;
        match result {
            Ok(OrderReply {
                order_id,
                slice_problems,
            }) => {
                let placed = format!("order {verb}: {order_id}");
                match slice_problems {
                    None => self.toast(ToastLevel::Success, placed),
                    Some(problems) => {
                        self.toast(ToastLevel::Error, format!("{placed}, {problems}"));
                    }
                }
            }
            Err(err) => {
                self.toast(
                    ToastLevel::Error,
                    format!("order {verb} request failed: {err}"),
                );
            }
        }
        data::spawn_refresh_orders(self.client.clone(), self.events_tx.clone());
        data::spawn_refresh_positions(self.client.clone(), self.events_tx.clone());
    }

    /// Reviews the order again as an AMO, which can fill at another price in the
    /// next session. The ticket under the review stays a regular one.
    pub(in crate::tui::app) fn on_amo_needed(&mut self) {
        self.pending_action = false;
        let Some(ticket) = self.placed_ticket.take() else {
            return;
        };
        // A review must not come up under what the user does by now.
        if !self.modals.is_empty() {
            // Shown for every order, also when the last one got the same answer.
            self.toast(
                ToastLevel::Error,
                format!(
                    "{} order not placed: Kite takes it only as an after-market order (AMO) now. \
                     Place it again to review it as AMO",
                    ticket.label()
                ),
            );
            return;
        }
        self.review_ticket(ticket, TicketReview::Amo);
        // The ticket was closed while the order was on its way.
        self.sync_subscriptions();
        if let Some(Modal::Confirm(review)) = self.modals.last() {
            review.viewport.opened_by_itself();
        }
        self.toast(
            ToastLevel::Info,
            "not placed yet: Kite takes this only as an after-market order (AMO) now",
        );
    }

    pub(in crate::tui::app) fn on_holdings_authorised(&mut self, result: Result<String, String>) {
        self.pending_action = false;
        match result {
            Ok(url) => self.toast(
                ToastLevel::Success,
                format!("CDSL browser launch started: {url}"),
            ),

            Err(err) => self.toast(ToastLevel::Error, err),
        }
    }

    pub(in crate::tui::app) fn handle_data_error(&mut self, err: String) {
        if crate::app::errors::is_auth_error_text(&err) {
            self.expire_session();
        }
        self.toast_error(err);
    }

    pub(in crate::tui::app) fn expire_session(&mut self) {
        if self.ws_fatal.as_deref() != Some(SESSION_EXPIRED) {
            self.ws_fatal = Some(SESSION_EXPIRED.to_string());
            self.toast(
                ToastLevel::Error,
                "access token expired; recovering session",
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::test_support::test_app;

    #[test]
    fn handle_data_error_sets_ws_fatal_on_token_exception() {
        let mut app = test_app();
        app.handle_data_error("kite API error TokenException (HTTP 403): Invalid session".into());
        assert!(app.ws_fatal.is_some());
    }

    #[test]
    fn handle_data_error_does_not_set_ws_fatal_on_plain_403() {
        let mut app = test_app();
        app.handle_data_error("kite API error Forbidden (HTTP 403): no permission".into());
        assert!(app.ws_fatal.is_none());
    }
}
