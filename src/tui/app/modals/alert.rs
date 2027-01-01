use super::super::{App, Modal, ToastLevel};
use super::ato::{BasketKey, basket_key};
use crate::tui::alerts::{self, Attribute, Operator};
use crate::tui::data::Alert;
use crate::tui::form::{ControlIntent, FormIssue, FormViewport};
use crate::tui::text_input::TextInput;
use crate::tui::ticket::{NumberEdit, edit_signed_numeric, step_signed_number};
use crossterm::event::{KeyCode, KeyEvent};
use kiteconnect::{AlertParams, AlertRhsType, AlertStatus, AlertType, BasketWrite};

fn alert_lhs_exchange<'a>(exchange: &'a str, segment: &str) -> &'a str {
    if segment.eq_ignore_ascii_case("INDICES") {
        "INDICES"
    } else {
        exchange
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertFormFocus {
    Name,
    Kind,
    Attribute,
    Level,
    Operator,

    Basket,
}

impl AlertFormFocus {
    const ALL: [AlertFormFocus; 6] = [
        AlertFormFocus::Name,
        AlertFormFocus::Kind,
        AlertFormFocus::Attribute,
        AlertFormFocus::Level,
        AlertFormFocus::Operator,
        AlertFormFocus::Basket,
    ];

    /// The fields of a form. Only an ATO has a basket, which is last.
    fn rows(ato: bool) -> &'static [Self] {
        if ato { &Self::ALL } else { &Self::ALL[..5] }
    }

    fn cycle(self, delta: isize, ato: bool) -> Self {
        let rows = Self::rows(ato);
        let index = rows
            .iter()
            .position(|focus| *focus == self)
            .unwrap_or(0)
            .cast_signed();
        rows[(index + delta).rem_euclid(rows.len().cast_signed()) as usize]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertFormStage {
    Edit,

    Review,

    Submitting(crate::tui::data::AlertRequestId),
}

/// Where the level in the form comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelFrom {
    /// The current value, which follows the attribute. The first key replaces it.
    Suggestion,
    /// The same, but the cursor was moved in it, so a key edits it.
    SuggestionToEdit,
    User,
}

#[derive(Debug)]
pub struct AlertFormState {
    pub exchange: String,
    pub tradingsymbol: String,

    pub name: TextInput,
    pub instrument_token: u32,
    pub attribute: Attribute,
    pub level: TextInput,

    pub level_from: LevelFrom,
    pub operator: Operator,
    pub focus: AlertFormFocus,
    pub tick_size: f64,

    pub issue: Option<FormIssue<AlertFormFocus>>,

    pub uuid: Option<String>,

    /// The alert an edit started from.
    pub seen: Option<Box<Alert>>,

    pub status: AlertStatus,

    pub ato: bool,

    pub was_ato: bool,

    pub draft: alerts::AtoBasketDraft,

    pub basket_selected: usize,

    pub viewport: FormViewport,
    pub stage: AlertFormStage,
}

impl AlertFormState {
    pub fn focused_number(&mut self) -> Option<(&mut TextInput, NumberEdit)> {
        (self.stage == AlertFormStage::Edit && self.focus == AlertFormFocus::Level)
            .then_some((&mut self.level, edit_signed_numeric as NumberEdit))
    }

    /// The first character typed replaces a suggested level. A key that moves the
    /// cursor keeps the level, to edit it.
    fn edit_level(&mut self, key: KeyEvent) {
        let mut level = match key.code {
            KeyCode::Char(_) if self.level_from == LevelFrom::Suggestion => TextInput::default(),
            _ => self.level.clone(),
        };
        if edit_signed_numeric(&mut level, key) {
            self.clear_issue(AlertFormFocus::Level);
            self.level = level;
            self.level_from = LevelFrom::User;
        } else if matches!(
            key.code,
            KeyCode::Left | KeyCode::Right | KeyCode::Home | KeyCode::End
        ) {
            self.level = level;
            if self.level_from == LevelFrom::Suggestion {
                self.level_from = LevelFrom::SuggestionToEdit;
            }
        }
        self.viewport.request_reveal();
    }

    fn edit_name(&mut self, key: KeyEvent) {
        if self.name.key(key) {
            self.clear_issue(AlertFormFocus::Name);
        }
        self.viewport.request_reveal();
    }

    fn toggle_kind(&mut self) {
        if !self.ato
            && let Some(reason) = self.ato_ineligible_reason()
        {
            self.fail(FormIssue::at(AlertFormFocus::Kind, reason));
            return;
        }
        self.ato = !self.ato;
        self.issue = None;
        if !self.ato && self.focus == AlertFormFocus::Basket {
            self.focus = AlertFormFocus::Operator;
        }
        self.viewport.request_reveal();
    }

    pub fn label(&self) -> String {
        if self.exchange.is_empty() {
            self.tradingsymbol.clone()
        } else {
            format!("{}:{}", self.exchange, self.tradingsymbol)
        }
    }

    pub fn is_edit(&self) -> bool {
        self.uuid.is_some()
    }

    pub fn kind_label(&self) -> &'static str {
        if self.ato { "ATO" } else { "alert" }
    }

    pub fn visible(&self) -> &'static [AlertFormFocus] {
        AlertFormFocus::rows(self.ato)
    }

    pub fn clear_issue(&mut self, field: AlertFormFocus) {
        let Some(failed) = self.issue.as_ref().and_then(|issue| issue.field) else {
            return;
        };
        let controls = matches!(
            (field, failed),
            (AlertFormFocus::Attribute, AlertFormFocus::Level)
                | (AlertFormFocus::Kind, AlertFormFocus::Basket)
        );
        if failed == field || controls {
            self.issue = None;
        }
    }

    pub fn focus_field(&mut self, field: AlertFormFocus) {
        if self.visible().contains(&field) {
            self.focus = field;
            self.viewport.request_reveal();
        }
    }

    pub fn fail(&mut self, issue: FormIssue<AlertFormFocus>) {
        if let Some(field) = issue.field {
            self.focus_field(field);
            self.viewport.request_reveal();
        } else {
            // It is about the whole form, so it follows the last row.
            self.viewport.scroll_to_end();
        }
        self.issue = Some(issue);
    }

    pub fn fail_at(&mut self, field: AlertFormFocus, message: &str) {
        self.fail(FormIssue::at(field, message));
    }

    pub fn saves_enabled(&self) -> bool {
        self.status == AlertStatus::Enabled
    }

    pub fn edits_a_disabled_alert(&self) -> bool {
        self.is_edit() && !self.saves_enabled()
    }

    pub fn drops_the_basket(&self) -> bool {
        self.was_ato && !self.ato
    }

    pub fn ato_ineligible_reason(&self) -> Option<String> {
        alerts::ato_ineligible_reason(&self.exchange, &self.tradingsymbol)
    }

    pub fn basket_write(&self) -> Option<BasketWrite> {
        if !self.ato {
            return None;
        }
        self.draft.write(!self.was_ato)
    }

    pub fn save_blocker(&self) -> Option<FormIssue<AlertFormFocus>> {
        if !self.ato {
            return None;
        }
        if let Some(reason) = self.ato_ineligible_reason() {
            return Some(FormIssue::at(AlertFormFocus::Kind, reason));
        }
        self.basket_write()?;
        self.draft.is_empty().then(|| {
            FormIssue::at(
                AlertFormFocus::Basket,
                "an ATO needs at least one order; add one with a, or choose Simple",
            )
        })
    }

    pub(in crate::tui::app) fn params(&self, level: f64) -> AlertParams {
        let mut params = alerts::params(
            &self.name,
            &self.exchange,
            &self.tradingsymbol,
            self.attribute,
            self.operator,
            level,
            self.status == AlertStatus::Enabled,
        );
        if self.ato {
            params.alert_type = AlertType::Ato;
            params.basket = self.basket_write();
        }
        params
    }
}

impl App {
    fn seeded_level(&self, token: u32, attribute: Attribute, exchange: &str) -> String {
        let decimals = if attribute.is_price() {
            crate::tui::format::price_decimals(exchange)
        } else {
            2
        };
        self.tick(token)
            .and_then(|tick| attribute.current_value(tick))
            .map(|value| format!("{value:.decimals$}"))
            .unwrap_or_default()
    }

    pub(in crate::tui::app) fn open_alert_form(
        &mut self,
        exchange: &str,
        tradingsymbol: &str,
        token: u32,
        segment: &str,
    ) {
        let tick_size = self.alert_tick_size(token);
        let attribute = Attribute::LastTradedPrice;

        self.modals.push(Modal::Alert(Box::new(AlertFormState {
            exchange: alert_lhs_exchange(exchange, segment).to_string(),

            name: tradingsymbol.into(),
            tradingsymbol: tradingsymbol.to_string(),
            instrument_token: token,
            attribute,
            level: self.seeded_level(token, attribute, exchange).into(),
            level_from: LevelFrom::Suggestion,
            operator: Operator::GreaterThanOrEqual,
            focus: AlertFormFocus::Kind,
            tick_size,
            issue: None,
            uuid: None,
            seen: None,
            status: AlertStatus::Enabled,

            ato: false,
            was_ato: false,
            draft: alerts::AtoBasketDraft::new(),
            basket_selected: 0,
            viewport: FormViewport::default(),
            stage: AlertFormStage::Edit,
        })));
    }

    fn alert_token(&self, exchange: &str, tradingsymbol: &str) -> Option<u32> {
        self.instruments
            .as_ref()?
            .by_exact_symbol(tradingsymbol)
            .into_iter()
            .find(|inst| {
                alerts::lhs_matches(
                    exchange,
                    tradingsymbol,
                    &inst.exchange,
                    &inst.segment,
                    &inst.tradingsymbol,
                )
            })
            .map(|inst| inst.instrument_token)
    }

    /// Refuses a saved condition that the live prices already meet. Without
    /// them there is nothing to check.
    pub(in crate::tui::app) fn saved_condition_waits(&self, alert: &Alert) -> Result<(), String> {
        let live = |exchange: &str, tradingsymbol: &str, attribute: Attribute| {
            let token = self.alert_token(exchange, tradingsymbol)?;
            let is_live = if attribute == Attribute::LastTradedPrice {
                self.ltp_is_live(token)
            } else {
                self.quote_is_live(token)
            };
            attribute.current_value(self.tick(token).filter(|_| is_live)?)
        };
        let sides = || {
            let attribute = Attribute::from_wire(&alert.lhs_attribute)?;
            let operator = Operator::from_wire(&alert.operator)?;
            let value = live(&alert.lhs_exchange, &alert.lhs_tradingsymbol, attribute)?;
            let level = if alert.rhs_type == AlertRhsType::Constant.to_string() {
                alert.rhs_constant
            } else {
                live(
                    alert.rhs_exchange.as_deref()?,
                    alert.rhs_tradingsymbol.as_deref()?,
                    Attribute::from_wire(alert.rhs_attribute.as_deref()?)?,
                )?
            };
            Some((attribute, operator, value, level))
        };
        sides().map_or(Ok(()), |(attribute, operator, value, level)| {
            alerts::refuse_true_condition(attribute, operator, value, level, &alert.lhs_exchange)
        })
    }

    pub(in crate::tui::app) fn open_alert_edit(&mut self, alert: &Alert) {
        if self.alert_is_changing(alert) {
            return;
        }
        if alert.rhs_type != AlertRhsType::Constant.to_string() {
            self.toast(
                ToastLevel::Info,
                "instrument-vs-instrument alerts are read-only here, edit them on Kite Web"
                    .to_string(),
            );
            return;
        }
        let Some(attribute) = Attribute::from_wire(&alert.lhs_attribute) else {
            self.toast(
                ToastLevel::Info,
                format!(
                    "`{}` alerts are read-only here, edit them on Kite Web",
                    alert.lhs_attribute
                ),
            );
            return;
        };
        let Some(operator) = Operator::from_wire(&alert.operator) else {
            self.toast(
                ToastLevel::Info,
                format!(
                    "`{}` alerts are read-only here, edit them on Kite Web",
                    alert.operator
                ),
            );
            return;
        };

        let token = self
            .alert_token(&alert.lhs_exchange, &alert.lhs_tradingsymbol)
            .unwrap_or(0);
        let tick_size = self.alert_tick_size(token);
        self.modals.push(Modal::Alert(Box::new(AlertFormState {
            exchange: alert.lhs_exchange.clone(),
            tradingsymbol: alert.lhs_tradingsymbol.clone(),

            name: if alert.name.is_empty() {
                alert.lhs_tradingsymbol.as_str().into()
            } else {
                alert.name.as_str().into()
            },
            instrument_token: token,
            attribute,
            level: alert.rhs_constant.to_string().into(),

            level_from: LevelFrom::User,
            operator,
            focus: AlertFormFocus::Kind,
            tick_size,
            issue: None,
            uuid: Some(alert.uuid.clone()),
            seen: Some(Box::new(alert.clone())),
            status: alert.status,
            ato: crate::tui::data::alert_is_ato(alert),
            was_ato: crate::tui::data::alert_is_ato(alert),
            draft: match &alert.basket {
                Some(basket) => alerts::AtoBasketDraft::from_fetched(&basket.items),

                None if crate::tui::data::alert_is_ato(alert) => {
                    alerts::AtoBasketDraft::unavailable()
                }
                None => alerts::AtoBasketDraft::new(),
            },
            basket_selected: 0,
            viewport: FormViewport::default(),
            stage: AlertFormStage::Edit,
        })));
    }

    pub(in crate::tui::app) fn key_alert(&mut self, key: KeyEvent, mut state: Box<AlertFormState>) {
        if matches!(state.stage, AlertFormStage::Submitting(_)) {
            if key.code == KeyCode::Esc {
                return;
            }
            state.viewport.scroll_key(key.code);
            self.modals.push(Modal::Alert(state));
            return;
        }

        if state.stage == AlertFormStage::Review {
            match key.code {
                KeyCode::Esc => state.stage = AlertFormStage::Edit,

                KeyCode::Enter | KeyCode::Char('y') if self.confirms(key, &state.viewport) => {
                    self.send_alert_form(&mut state);
                }
                code => state.viewport.scroll_key(code),
            }
            self.modals.push(Modal::Alert(state));
            return;
        }
        if state.focus == AlertFormFocus::Basket {
            match basket_key(key, &mut state) {
                BasketKey::NotOurs => {}
                BasketKey::Handled => {
                    self.modals.push(Modal::Alert(state));
                    return;
                }

                BasketKey::AddOrder => {
                    self.modals.push(Modal::Alert(state));
                    self.open_ato_item_search();
                    return;
                }
                BasketKey::EditOrder => {
                    self.modals.push(Modal::Alert(state));
                    self.open_ato_item_edit();
                    return;
                }
            }
        }
        match key.code {
            KeyCode::Esc => return self.close_alert_draft(state),
            KeyCode::Tab => state.focus_field(state.focus.cycle(1, state.ato)),
            KeyCode::BackTab => state.focus_field(state.focus.cycle(-1, state.ato)),
            KeyCode::Enter if state.level.trim().is_empty() => {
                state.fail_at(AlertFormFocus::Level, "Enter a level to alert on.");
            }
            KeyCode::Enter => match self.stage_entered_alert_level(&mut state) {
                Ok(()) if state.stage == AlertFormStage::Edit => return,
                Ok(()) => {}
                Err(issue) => state.fail(issue),
            },
            KeyCode::PageUp => state.viewport.page(-1),
            KeyCode::PageDown => state.viewport.page(1),
            KeyCode::Up | KeyCode::Down if state.focus == AlertFormFocus::Level => {
                let direction: i8 = if key.code == KeyCode::Up { 1 } else { -1 };
                let current_value = self
                    .tick(state.instrument_token)
                    .and_then(|tick| state.attribute.current_value(tick))
                    .unwrap_or(0.0);
                state.level =
                    step_signed_number(&state.level, state.tick_size, direction, current_value)
                        .into();
                state.level_from = LevelFrom::User;
                state.clear_issue(AlertFormFocus::Level);
                state.viewport.request_reveal();
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Char(' ')
                if !matches!(state.focus, AlertFormFocus::Name | AlertFormFocus::Level) =>
            {
                let intent = if key.code == KeyCode::Left {
                    ControlIntent::Previous
                } else {
                    ControlIntent::Next
                };
                let focus = state.focus;
                self.select_alert(&mut state, focus, intent);
            }
            _ if state.focus == AlertFormFocus::Name => state.edit_name(key),
            _ if state.focus == AlertFormFocus::Level => state.edit_level(key),
            _ => {}
        }
        self.modals.push(Modal::Alert(state));
    }

    fn close_alert_draft(&mut self, state: Box<AlertFormState>) {
        if !state.draft.is_unchanged() {
            self.modals.push(Modal::Alert(state));
            self.modals.push(Modal::Confirm(Box::new(
                crate::tui::ticket::ConfirmState::plain(
                    "Discard alert basket changes?".to_string(),
                    vec![(
                        "Draft".to_string(),
                        "Unsaved basket changes will be lost".to_string(),
                    )],
                    crate::tui::ticket::PendingAction::DiscardAlertDraft,
                ),
            )));
        }
    }

    fn stage_entered_alert_level(
        &mut self,
        state: &mut AlertFormState,
    ) -> Result<(), FormIssue<AlertFormFocus>> {
        let level = self.check_alert(state)?;
        self.stage_alert_save(state, level)
    }

    /// The level to save, if the form can be saved as things are now. The price
    /// and the alert on Kite can both change while the form or its review is open.
    pub(super) fn check_alert(
        &self,
        state: &AlertFormState,
    ) -> Result<f64, FormIssue<AlertFormFocus>> {
        self.check_edited_alert(state)?;
        alerts::validate_name(&state.name)
            .map_err(|message| FormIssue::at(AlertFormFocus::Name, message))?;
        let level = state
            .level
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|level| level.is_finite())
            .ok_or_else(|| FormIssue::at(AlertFormFocus::Level, "Level must be a number."))?;
        // A disabled alert cannot fire, so it may be saved with a condition that is true.
        let current_value = self
            .tick(state.instrument_token)
            .filter(|_| state.saves_enabled())
            .and_then(|tick| state.attribute.current_value(tick));

        alerts::validate_level(
            state.attribute,
            state.operator,
            level,
            current_value,
            &state.exchange,
        )
        .map_err(|message| FormIssue::at(AlertFormFocus::Level, message))?;
        Ok(level)
    }

    /// An edit sends the whole condition and status, and its basket changes
    /// apply to the orders it started from.
    fn check_edited_alert(&self, state: &AlertFormState) -> Result<(), FormIssue<AlertFormFocus>> {
        let (Some(seen), Some(alerts)) = (&state.seen, &self.alerts) else {
            return Ok(());
        };
        let Some(alert) = alerts.iter().find(|alert| alert.uuid == seen.uuid) else {
            return Err(FormIssue::general(
                "this alert is no longer on your account",
            ));
        };
        if alerts::same_alert(seen, alert) {
            return Ok(());
        }
        Err(FormIssue::general(format!(
            "this alert changed on Kite: {}, {}. Close this form and edit it again",
            crate::tui::data::alert_condition(alert),
            alert.status
        )))
    }

    pub(in crate::tui::app) fn select_alert(
        &mut self,
        state: &mut AlertFormState,
        field: AlertFormFocus,
        intent: ControlIntent,
    ) {
        if !state.visible().contains(&field) {
            return;
        }
        state.focus_field(field);
        state.clear_issue(field);
        match field {
            AlertFormFocus::Kind => {
                let wanted = match intent {
                    ControlIntent::Focus => return,
                    ControlIntent::Option(index) => index == 1,
                    ControlIntent::Previous | ControlIntent::Next => !state.ato,
                };
                if wanted != state.ato {
                    state.toggle_kind();
                }
            }
            AlertFormFocus::Attribute => {
                let delta = match intent {
                    ControlIntent::Previous => -1,
                    ControlIntent::Next => 1,
                    ControlIntent::Focus | ControlIntent::Option(_) => return,
                };
                state.attribute = state.attribute.cycle(delta);

                if state.level_from != LevelFrom::User {
                    state.level = self
                        .seeded_level(state.instrument_token, state.attribute, &state.exchange)
                        .into();
                    state.level_from = LevelFrom::Suggestion;
                }
                state.clear_issue(AlertFormFocus::Attribute);
            }
            AlertFormFocus::Operator => {
                let operators = crate::tui::alerts::Operator::ALL;
                let current = operators
                    .iter()
                    .position(|operator| *operator == state.operator)
                    .unwrap_or(0);
                if let Some(next) = intent.pick(current, operators.len()) {
                    state.operator = operators[next];
                }
            }

            AlertFormFocus::Basket => {
                if let ControlIntent::Option(index) = intent
                    && index < state.draft.len()
                {
                    state.basket_selected = index;
                }
            }
            AlertFormFocus::Name | AlertFormFocus::Level => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::super::super::test_support::{
        H, W, alert_form, ato_alert, char_key, char_key_code, issue_message, master_inst, mock_app,
        screen, server_alert, test_app,
    };
    use super::super::super::{AlertFormFocus, App, Modal};
    use super::{AlertFormStage, AlertFormState, LevelFrom};
    use crate::tui::alerts::{self, Attribute, Operator};

    use crate::tui::instruments::InstrumentStore;
    use crate::tui::marketwatch::WatchItem;
    use crate::tui::workspace::PaneId;
    use crossterm::event::KeyCode;
    use kiteconnect::AlertStatus;
    use kiteconnect::ticker::Tick;
    use std::sync::Arc;

    #[test]
    fn alert_form_focus_cycles_and_only_level_accepts_numeric_input() {
        let mut app = test_app();
        app.key_alert(
            char_key_code(KeyCode::Right),
            alert_form(1, Attribute::LastTradedPrice, Operator::GreaterThanOrEqual),
        );
        let Some(Modal::Alert(state)) = app.modals.pop() else {
            panic!("the form remains open after changing an attribute");
        };
        assert_eq!(state.focus, AlertFormFocus::Attribute);
        assert_eq!(state.attribute, Attribute::HighPrice);
        assert_eq!(state.level.len(), 0);

        app.key_alert(char_key_code(KeyCode::Tab), state);
        let Some(Modal::Alert(state)) = app.modals.pop() else {
            panic!("Tab keeps the form open");
        };
        assert_eq!(state.focus, AlertFormFocus::Level);
        app.key_alert(char_key_code(KeyCode::Char('9')), state);
        let Some(Modal::Alert(state)) = app.modals.pop() else {
            panic!("numeric level edit keeps the form open");
        };
        assert_eq!(state.level, "9");

        app.key_alert(char_key_code(KeyCode::Tab), state);
        let Some(Modal::Alert(state)) = app.modals.pop() else {
            panic!("Tab keeps the form open");
        };
        assert_eq!(state.focus, AlertFormFocus::Operator);
        app.key_alert(char_key_code(KeyCode::Right), state);
        let Some(Modal::Alert(state)) = app.modals.pop() else {
            panic!("operator selection keeps the form open");
        };
        assert_eq!(state.operator, Operator::LessThan);

        app.key_alert(char_key_code(KeyCode::BackTab), state);
        let Some(Modal::Alert(state)) = app.modals.pop() else {
            panic!("BackTab keeps the form open");
        };
        assert_eq!(state.focus, AlertFormFocus::Level);
    }

    #[test]
    fn a_pasted_level_replaces_the_suggested_one() {
        let mut app = test_app();
        let mut state = alert_form(1, Attribute::LastTradedPrice, Operator::GreaterThanOrEqual);
        state.focus = AlertFormFocus::Level;
        state.level = "1520.55".into();
        state.level_from = LevelFrom::Suggestion;
        app.modals.push(Modal::Alert(state));
        for (pasted, level) in [("1500-1510", "1520.55"), ("1,500.5", "1500.5")] {
            app.on_paste(pasted);
            assert!(matches!(app.modals.last(), Some(Modal::Alert(state)) if state.level == level));
        }
    }

    #[test]
    fn alert_change_thresholds_accept_and_step_negative_values() {
        let mut app = test_app();
        let mut state = alert_form(1, Attribute::DayChangePercent, Operator::LessThanOrEqual);
        state.focus = AlertFormFocus::Level;
        app.key_alert(char_key_code(KeyCode::Char('-')), state);
        let Some(Modal::Alert(state)) = app.modals.pop() else {
            panic!("signed edit keeps the form open");
        };
        app.key_alert(char_key_code(KeyCode::Char('3')), state);
        let Some(Modal::Alert(state)) = app.modals.pop() else {
            panic!("signed edit keeps the form open");
        };
        assert_eq!(state.level, "-3");
        app.key_alert(char_key_code(KeyCode::Up), state);
        let Some(Modal::Alert(state)) = app.modals.pop() else {
            panic!("signed step keeps the form open");
        };
        assert_eq!(state.level, "-2.95");
    }

    #[tokio::test]
    async fn a_currency_alert_starts_from_the_exact_price() {
        for (exchange, price) in [("CDS", "83.1225"), ("NSE", "83.12")] {
            let mut app = test_app();
            let mut tick = Tick::default();
            tick.instrument_token = 7;
            tick.last_price = Some(83.1225);
            tick.volume = Some(1_000);
            app.ticks.insert(7, tick);
            app.open_alert_form(exchange, "USDINR26DECFUT", 7, exchange);
            let Some(Modal::Alert(state)) = app.modals.last() else {
                panic!("the alert form must be open");
            };
            assert_eq!(state.level, price);
            assert_eq!(
                app.seeded_level(7, Attribute::VolumeTraded, exchange),
                "1000.00"
            );
        }
    }

    #[tokio::test]
    async fn the_level_prefill_follows_the_attribute_until_the_user_types() {
        let mut app = test_app();
        app.ephemeral = true;
        app.set_pane(PaneId::TradingWatch);
        app.watch.test_push(WatchItem {
            exchange: "NSE".into(),
            tradingsymbol: "INFY".into(),
            instrument_token: 408_065,
            segment: "NSE".into(),
            ..WatchItem::default()
        });
        app.ticks.insert(408_065, {
            let mut value = Tick::default();
            value.instrument_token = 408_065;
            value.last_price = Some(1520.0);
            value.volume = Some(1_000);
            value
        });

        app.on_key(char_key('a'));
        let Some(Modal::Alert(state)) = app.modals.last() else {
            panic!("a must open the alert form");
        };
        assert_eq!(state.level, "1520.00", "seeded from the LTP it opens on");

        app.on_key(char_key_code(KeyCode::Tab));
        for _ in 0..11 {
            app.on_key(char_key_code(KeyCode::Right));
        }
        let Some(Modal::Alert(state)) = app.modals.last() else {
            panic!("the form must stay open while the attribute cycles");
        };
        assert_eq!(state.attribute, Attribute::VolumeTraded);
        assert_eq!(
            state.level, "1000.00",
            "an untouched prefill follows the attribute"
        );

        app.on_key(char_key_code(KeyCode::Tab));
        for ch in "2500".chars() {
            app.on_key(char_key(ch));
        }
        app.on_key(char_key_code(KeyCode::BackTab));
        app.on_key(char_key_code(KeyCode::Left));
        let Some(Modal::Alert(state)) = app.modals.last() else {
            panic!("the form must still be open");
        };
        assert_eq!(state.level, "2500", "a typed level is never overwritten");
    }

    #[tokio::test]
    async fn the_form_reports_its_refusals_without_discarding_the_condition() {
        let mut app = test_app();
        app.set_alerts(vec![server_alert("INFY", "NSE", ">=", 110.0)]);

        app.modals.push(Modal::Alert(alert_form(
            100,
            Attribute::LastTradedPrice,
            Operator::GreaterThanOrEqual,
        )));
        app.on_key(char_key_code(KeyCode::Enter));
        let Some(Modal::Alert(state)) = app.modals.last() else {
            panic!("a blank level must keep the form open");
        };
        assert_eq!(issue_message(state), Some("Enter a level to alert on."));

        app.modals.clear();
        let mut state = alert_form(
            100,
            Attribute::LastTradedPrice,
            Operator::GreaterThanOrEqual,
        );
        state.level = "110".into();
        app.modals.push(Modal::Alert(state));
        app.on_key(char_key_code(KeyCode::Enter));
        let Some(Modal::Alert(state)) = app.modals.last() else {
            panic!("a duplicate must keep the form open");
        };
        assert_eq!(
            issue_message(state),
            Some("this alert already exists on your account")
        );
        assert_eq!(
            state.issue.as_ref().and_then(|issue| issue.field),
            None,
            "a refused request belongs to no field"
        );
        assert_eq!(state.level, "110", "the typed condition must survive");
    }

    #[test]
    fn editing_a_disabled_alert_is_flagged_as_still_muted() {
        let mut app = test_app();
        let mut fired = server_alert("INFY", "NSE", ">=", 110.0);
        fired.status = AlertStatus::Disabled;
        fired.alert_count = 1;
        app.set_alerts(vec![fired.clone()]);

        app.open_alert_edit(&fired);
        let Some(Modal::Alert(state)) = app.modals.last() else {
            panic!("e must open the edit form");
        };
        assert!(state.edits_a_disabled_alert());

        app.modals.clear();
        app.open_alert_edit(&server_alert("INFY", "NSE", ">=", 110.0));
        let Some(Modal::Alert(state)) = app.modals.last() else {
            panic!("e must open the edit form");
        };
        assert!(!state.edits_a_disabled_alert());
        assert!(
            !alert_form(
                100,
                Attribute::LastTradedPrice,
                Operator::GreaterThanOrEqual
            )
            .edits_a_disabled_alert()
        );
    }

    #[test]
    fn an_index_row_creates_its_alert_under_the_indices_exchange() {
        let mut app = test_app();
        app.ephemeral = true;
        app.set_pane(PaneId::TradingWatch);
        app.watch.test_push(WatchItem {
            exchange: "NSE".into(),
            tradingsymbol: "NIFTY 50".into(),
            instrument_token: 256_265,
            segment: "INDICES".into(),
            ..WatchItem::default()
        });

        app.on_key(char_key('a'));
        let Some(Modal::Alert(state)) = app.modals.last() else {
            panic!("a must open the alert form for an index too");
        };
        assert_eq!(state.exchange, "INDICES");
        assert_eq!(state.tradingsymbol, "NIFTY 50");

        assert!(alerts::lhs_matches(
            &state.exchange,
            &state.tradingsymbol,
            "NSE",
            "INDICES",
            "NIFTY 50"
        ));
    }

    #[tokio::test]
    async fn editing_an_alert_without_a_live_price_still_saves() {
        let mut app = test_app();
        let alert = server_alert("INFY", "NSE", ">=", 110.0);
        app.set_alerts(vec![alert.clone()]);
        app.open_alert_edit(&alert);
        let Some(Modal::Alert(state)) = app.modals.pop() else {
            panic!("e must open the edit form");
        };
        assert!(state.is_edit());
        assert_eq!(
            app.live_ltp(state.instrument_token),
            None,
            "an unsubscribed instrument has no live price"
        );

        app.key_alert(char_key_code(KeyCode::Enter), state);
        match app.modals.last() {
            None => {}
            Some(Modal::Alert(state)) => {
                panic!("the edit was refused: {:?}", state.issue)
            }
            Some(_) => panic!("unexpected modal after submitting the edit form"),
        }
    }

    #[test]
    fn alert_edit_resolves_its_instrument_by_exact_symbol() {
        let mut app = test_app();
        let mut rows = vec![master_inst("NSE", "INDICES", "NIFTY 50", 256_265)];
        for i in 0..40u32 {
            rows.push(master_inst(
                "NFO",
                "NFO-OPT",
                &format!("NIFTY24AUG{}CE", 20_000 + i * 50),
                900_000 + i,
            ));
        }
        app.instruments = Some(Arc::new(InstrumentStore::new(rows)));

        let alert = server_alert("NIFTY 50", "INDICES", ">=", 27_000.0);
        app.open_alert_edit(&alert);
        let Some(Modal::Alert(state)) = app.modals.last() else {
            panic!("e must open the edit form");
        };
        assert_eq!(
            state.instrument_token, 256_265,
            "the index row must be found among its own option strikes"
        );
    }

    #[test]
    fn editing_an_alert_never_renames_it() {
        let mut app = test_app();
        let mut alert = server_alert("INFY", "NSE", ">=", 110.0);
        alert.name = "buy the dip INFY".into();
        app.set_alerts(vec![alert.clone()]);
        app.open_alert_edit(&alert);
        let Some(Modal::Alert(state)) = app.modals.last() else {
            panic!("e must open the edit form");
        };
        assert_eq!(
            state.params(120.0).name,
            "buy the dip INFY",
            "a level edit must not rename the alert"
        );

        assert_eq!(
            alert_form(
                408_065,
                Attribute::LastTradedPrice,
                Operator::GreaterThanOrEqual,
            )
            .params(120.0)
            .name,
            "INFY"
        );
    }

    fn name_form(app: &mut App) -> &mut AlertFormState {
        let Some(Modal::Alert(state)) = app.modals.last_mut() else {
            panic!("the alert form is open");
        };
        state
    }

    #[test]
    fn the_name_field_takes_text_and_every_key_that_chooses_elsewhere() {
        use KeyCode::{BackTab, Backspace, Char, Delete, End, Home, Left, Right};
        let mut app = test_app();
        app.open_alert_form("NSE", "INFY", 408_065, "NSE");
        assert_eq!(
            name_form(&mut app).name,
            "INFY",
            "the default is the symbol"
        );
        app.on_key(char_key_code(BackTab));
        assert_eq!(name_form(&mut app).focus, AlertFormFocus::Name);
        for (keys, name) in [
            (
                &[Char(' '), Char('h'), Char('l'), Char('a')][..],
                "INFY hla",
            ),
            (&[Left, Left, Delete, Backspace, Backspace], "INFYa"),
            (&[Home, Right, Char('-')], "I-NFYa"),
            (&[End, Char('7'), KeyCode::Up], "I-NFYa7"),
        ] {
            for key in keys {
                app.on_key(char_key_code(*key));
            }
            assert_eq!(name_form(&mut app).name, name, "{keys:?}");
        }
        app.on_paste(" dip\nq");
        let state = name_form(&mut app);
        assert_eq!(state.name, "I-NFYa7 dip", "only the first line is pasted");
        assert!(!state.ato, "a key for the name chose the type");
    }

    #[tokio::test]
    async fn a_name_kite_does_not_take_is_refused_on_its_field() {
        let long = "x".repeat(101);
        for name in ["", "   ", &long] {
            for ato in [false, true] {
                let mut app = test_app();
                let alert = if ato {
                    ato_alert()
                } else {
                    server_alert("INFY", "NSE", ">=", 110.0)
                };
                app.open_alert_edit(&alert);
                name_form(&mut app).name = name.into();
                app.on_key(char_key_code(KeyCode::Enter));
                let state = name_form(&mut app);
                assert_eq!(state.stage, AlertFormStage::Edit);
                assert_eq!(state.focus, AlertFormFocus::Name);
                assert_eq!(
                    issue_message(state),
                    Some("alert name must contain 1 to 100 characters")
                );
                app.on_key(char_key('a'));
                assert_eq!(name_form(&mut app).issue, None, "an edit clears it");
                assert!(!app.has_writes_in_flight());
            }
        }
    }

    #[tokio::test]
    async fn a_new_name_is_sent_for_simple_and_ato_alerts() {
        use KeyCode::{BackTab, Char, Delete, Enter, Home};
        for (edit, ato, method, name) in [
            (false, false, "POST", "GINFY"),
            (true, false, "PUT", "Guy gold"),
            (true, true, "PUT", "Guy gold"),
        ] {
            let server = httpmock::MockServer::start_async().await;
            let write = server
                .mock_async(|when, then| {
                    when.method(method)
                        .form_urlencoded_tuple("name", name)
                        .form_urlencoded_tuple("type", if ato { "ato" } else { "simple" })
                        .form_urlencoded_tuple_missing("basket");
                    then.status(200).body(r#"{"status":"success","data":{}}"#);
                })
                .await;
            let (mut app, mut events) = mock_app(&server);
            if edit {
                let mut alert = if ato {
                    ato_alert()
                } else {
                    server_alert("INFY", "NSE", ">=", 110.0)
                };
                alert.name = "buy gold".into();
                if !ato {
                    alert.status = AlertStatus::Disabled;
                }
                app.set_alerts(vec![alert.clone()]);
                app.open_alert_edit(&alert);
                let form = name_form(&mut app);
                assert_eq!(form.name, "buy gold");
                if !ato {
                    // It is disabled, so its condition may be true now.
                    form.instrument_token = 408_065;
                    app.ticks.insert(
                        408_065,
                        crate::tui::app::test_support::ltp_tick(408_065, 200.0),
                    );
                }
            } else {
                app.open_alert_form("NSE", "INFY", 408_065, "NSE");
                name_form(&mut app).level = "110".into();
            }
            let keys = if edit {
                &[BackTab, Home, Delete, Char('G'), Enter][..]
            } else {
                &[BackTab, Home, Char('G'), Enter]
            };
            for key in keys {
                app.on_key(char_key_code(*key));
            }
            if ato {
                assert_eq!(name_form(&mut app).stage, AlertFormStage::Review);
                let review = screen(&app, W, H);
                assert!(review.contains("Name: Guy gold"), "{review}");
                app.on_key(char_key('y'));
            }
            let reply = tokio::time::timeout(std::time::Duration::from_secs(5), events.recv());
            reply.await.expect("Kite answers").expect("an event");
            write.assert_calls_async(1).await;
        }
    }

    #[test]
    fn editing_an_ato_loads_its_basket_and_preserves_it_untouched() {
        let mut app = test_app();
        let alert = ato_alert();

        app.open_alert_edit(&alert);
        let Some(Modal::Alert(state)) = app.modals.last() else {
            panic!("an ATO must open for editing");
        };
        assert!(state.ato && state.was_ato);
        assert_eq!(state.draft.len(), 1);
        assert_eq!(state.draft.items()[0].label(), "NSE:GOLDBEES");
        assert_eq!(
            state.basket_write(),
            None,
            "an untouched basket must be omitted, not resent"
        );
        let call = kiteconnect::KiteConnect::builder("test-key")
            .build()
            .unwrap()
            .modify_alert("uuid", state.params(110.0));
        let kiteconnect::Body::Form(form) = call.request().body() else {
            panic!("an alert is a form");
        };
        assert!(form.iter().any(|(k, v)| k == "type" && v == "ato"));
        assert!(
            !form.iter().any(|(k, _)| k == "basket"),
            "a condition-only ATO edit must send no basket field"
        );
    }

    #[test]
    fn the_form_opens_simple_and_ato_is_chosen_on_the_kind_row() {
        let mut app = test_app();
        app.open_alert_form("NSE", "INFY", 408_065, "NSE");
        let Some(Modal::Alert(state)) = app.modals.last() else {
            panic!("the form must open");
        };
        assert!(!state.ato, "a keystroke must not arm orders");
        assert_eq!(state.focus, AlertFormFocus::Kind);
        assert!(state.draft.is_empty());

        app.on_key(char_key_code(KeyCode::Right));
        let Some(Modal::Alert(state)) = app.modals.last() else {
            panic!("the form must stay open");
        };
        assert!(state.ato);
        assert!(
            state.draft.is_empty(),
            "choosing ATO must not invent an order the user never described"
        );

        app.on_key(char_key_code(KeyCode::Left));
        let Some(Modal::Alert(state)) = app.modals.last() else {
            panic!("the form must stay open");
        };
        assert!(!state.ato);
    }

    #[test]
    fn an_excluded_condition_instrument_refuses_ato() {
        let mut app = test_app();
        app.open_alert_form("MCX", "GOLDM25SEPFUT", 0, "MCX");
        app.on_key(char_key_code(KeyCode::Right));
        let Some(Modal::Alert(state)) = app.modals.last() else {
            panic!("the form must stay open");
        };
        assert!(!state.ato, "MCX conditions cannot place orders");
        assert!(
            issue_message(state).is_some_and(|err| err.contains("MCX")),
            "the refusal must say why: {:?}",
            state.issue
        );
        assert_eq!(
            state.issue.as_ref().and_then(|issue| issue.field),
            Some(AlertFormFocus::Kind),
            "an ineligible ATO is a fact about the Type row"
        );
    }

    #[tokio::test]
    async fn an_ato_whose_basket_was_not_attached_can_still_be_edited() {
        let mut app = test_app();
        let unattached = {
            let mut row = ato_alert();
            row.basket = None;
            row
        };
        app.open_alert_edit(&unattached);
        let Some(Modal::Alert(state)) = app.modals.last() else {
            panic!("an ATO with no attached basket must still open");
        };
        assert!(state.ato && state.was_ato);
        assert!(state.draft.is_empty());
        assert_eq!(
            state.basket_write(),
            None,
            "a write that says nothing about the basket preserves it"
        );
        assert_eq!(
            state.save_blocker(),
            None,
            "an unstated basket is not an empty one"
        );

        app.modals.clear();
        app.open_alert_edit(&ato_alert());
        for _ in 0..4 {
            app.on_key(char_key_code(KeyCode::Tab));
        }
        app.on_key(char_key('d'));
        let Some(Modal::Alert(state)) = app.modals.last() else {
            panic!("open");
        };
        assert!(state.draft.is_empty());
        assert!(
            state
                .save_blocker()
                .is_some_and(|err| err.message.contains("at least one order")),
            "removing every order must be refused, not silently downgraded"
        );
    }

    #[test]
    fn alert_edit_round_trips_fractional_constants_without_rounding() {
        let mut app = test_app();
        let alert = server_alert("INFY", "NSE", ">", 1.2345);
        app.open_alert_edit(&alert);
        let Some(Modal::Alert(state)) = app.modals.last() else {
            panic!("alert edit must open");
        };
        assert_eq!(state.level, "1.2345");
        assert_eq!(
            state
                .params(state.level.parse().unwrap())
                .rhs_constant
                .to_bits(),
            1.2345_f64.to_bits()
        );
    }

    #[test]
    fn editing_preserves_every_supported_operator_and_high_price_payload() {
        let mut app = test_app();
        let mut high_price = server_alert("INFY", "NSE", ">", 120.0);
        high_price.lhs_attribute = "HighPrice".into();
        app.open_alert_edit(&high_price);
        let Some(Modal::Alert(state)) = app.modals.pop() else {
            panic!("a HighPrice alert must open for editing");
        };
        assert_eq!(state.attribute, Attribute::HighPrice);
        assert_eq!(state.operator, Operator::GreaterThan);
        let call = kiteconnect::KiteConnect::builder("test-key")
            .build()
            .unwrap()
            .modify_alert("uuid", state.params(130.0));
        let kiteconnect::Body::Form(payload) = call.request().body() else {
            panic!("an alert is a form");
        };
        assert!(
            payload
                .iter()
                .any(|(key, value)| key == "lhs_attribute" && value == "HighPrice")
        );
        assert!(
            payload
                .iter()
                .any(|(key, value)| key == "operator" && value == ">")
        );

        for (wire, operator) in [
            ("==", Operator::Equal),
            (">", Operator::GreaterThan),
            (">=", Operator::GreaterThanOrEqual),
            ("<", Operator::LessThan),
            ("<=", Operator::LessThanOrEqual),
        ] {
            app.open_alert_edit(&server_alert("INFY", "NSE", wire, 110.0));
            let Some(Modal::Alert(state)) = app.modals.pop() else {
                panic!("{wire} must not be rewritten or rejected");
            };
            assert_eq!(state.operator, operator);
            assert_eq!(state.params(120.0).operator.to_string(), wire);
        }
    }

    #[test]
    fn unknown_conditions_and_instrument_rhs_are_read_only_with_kite_web_guidance() {
        let mut app = test_app();
        let mut unknown_attribute = server_alert("INFY", "NSE", ">=", 110.0);
        unknown_attribute.lhs_attribute = "FutureAttribute".into();
        app.open_alert_edit(&unknown_attribute);
        assert!(app.modals.is_empty());
        assert!(
            app.toasts()
                .iter()
                .any(|toast| toast.text.contains("Kite Web"))
        );

        app.open_alert_edit(&server_alert("INFY", "NSE", "!=", 110.0));
        assert!(app.modals.is_empty());

        let mut instrument_rhs = server_alert("INFY", "NSE", ">=", 110.0);
        instrument_rhs.rhs_type = "instrument".into();
        app.open_alert_edit(&instrument_rhs);
        assert!(app.modals.is_empty());
    }
}
