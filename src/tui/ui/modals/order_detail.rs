use super::layout::{draw_scrolled_body, modal_block};
use crate::tui::app::{App, OrderDetailState};
use crate::tui::data::Order;

use crate::tui::format;
use crate::tui::ui::centered;
use crate::tui::ui::text::wrap_prose;
use ratatui::Frame;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

const LABEL_W: u16 = 11;

pub(super) fn draw_order_detail(frame: &mut Frame, state: &OrderDetailState, app: &App) {
    let order = &state.order;
    let box_width: u16 = 58.min(frame.area().width);
    let lines = order_lines(state, app.privacy, box_width.saturating_sub(2));

    let rows = u16::try_from(lines.len()).unwrap_or(u16::MAX);
    let height = rows.saturating_add(2).min(frame.area().height);
    let area = centered(frame.area(), box_width, height);
    let inner = modal_block(
        frame,
        app,
        area,
        format!(" Order {} ", order.order_id),
        Style::default().fg(format::accent()),
    );
    draw_scrolled_body(frame, app, inner, lines, &state.viewport);
}

fn order_lines(state: &OrderDetailState, privacy: bool, width: u16) -> Vec<Line<'static>> {
    let order = &state.order;
    let label_width = usize::from(LABEL_W);
    let value_width = usize::from(width.saturating_sub(LABEL_W));
    let mut lines = Vec::new();
    for (key, value) in order_fields(order, privacy) {
        let mut label = key;
        for row in wrap_prose(&value, value_width) {
            lines.push(Line::from(vec![
                Span::styled(format!("{label:<label_width$}"), format::dim()),
                Span::raw(row),
            ]));
            label.clear();
        }
    }

    let wrapped = |text: &str, style: Style| {
        wrap_prose(text, usize::from(width))
            .into_iter()
            .map(move |row| Line::from(Span::styled(row, style)))
    };
    let error = Style::default().fg(format::error());
    if let Some(message) = order
        .status_message
        .as_deref()
        .map(str::trim)
        .filter(|message| !message.is_empty())
    {
        lines.push(Line::default());
        lines.push(Line::from(Span::styled("Message", format::dim())));
        lines.extend(wrapped(message, error));
    }

    lines.push(Line::default());
    match &state.history {
        None => lines.push(Line::from(Span::styled("loading history…", format::dim()))),
        Some(Err(err)) => lines.extend(wrapped(&format!("history unavailable: {err}"), error)),
        Some(Ok(history)) => {
            lines.push(Line::from(Span::styled("HISTORY", format::dim())));
            lines.extend(history.iter().map(|entry| history_line(entry, privacy)));
        }
    }
    lines
}

fn history_line(entry: &Order, privacy: bool) -> Line<'static> {
    let time = entry.order_timestamp.format("%H:%M:%S").to_string();
    let filled = if privacy {
        format::MASK.to_string()
    } else {
        format!("{}/{}", entry.filled_quantity, entry.quantity)
    };
    Line::from(vec![
        Span::styled(format!("{time:<10}"), format::dim()),
        Span::raw(format!("{:<18} {filled}", entry.status)),
    ])
}

fn order_fields(order: &Order, privacy: bool) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = vec![
        ("Time".into(), order.order_timestamp.to_string()),
        (
            "Symbol".into(),
            format!("{}:{}", order.exchange, order.tradingsymbol),
        ),
        (
            "Side".into(),
            format!(
                "{} {} {}",
                order.transaction_type, order.order_type, order.product
            ),
        ),
        (
            "Qty".into(),
            if privacy {
                format::MASK.into()
            } else {
                format!(
                    "{} filled / {} total ({} pending)",
                    order.filled_quantity, order.quantity, order.pending_quantity
                )
            },
        ),
        (
            "Price".into(),
            format::exchange_price(order.price, &order.exchange),
        ),
        (
            "Trigger".into(),
            format::exchange_price(order.trigger_price, &order.exchange),
        ),
        (
            "Avg fill".into(),
            format::exchange_price(order.average_price, &order.exchange),
        ),
        (
            "Validity".into(),
            crate::tui::data::order_validity_label(order),
        ),
        ("Variety".into(), order.variety.clone()),
        ("Status".into(), order.status.clone()),
        (
            "Exch ID".into(),
            order
                .exchange_order_id
                .clone()
                .unwrap_or_else(|| "not assigned".into()),
        ),
    ];
    if let Some(time) = order.exchange_timestamp {
        rows.push(("Exch time".into(), time.to_string()));
    }
    if !crate::tui::data::order_kind_label(order).is_empty() {
        rows.insert(
            9,
            (
                "Kind".into(),
                crate::tui::data::order_kind_label(order).to_string(),
            ),
        );
    }
    rows
}

#[cfg(test)]
mod render_tests {
    use super::super::render_tests::{rendered_text, test_app};
    use super::draw_order_detail;
    use crate::tui::app::OrderDetailState;
    use crate::tui::data::Order;
    use crate::tui::form::FormViewport;

    #[test]
    fn a_narrow_rejection_keeps_the_whole_reason() {
        let mut order: Order = crate::tui::data::test_models::order();
        order.order_id = "251009000000001".into();
        order.order_timestamp = "2026-09-09T10:15:00".parse().unwrap();
        order.status = "REJECTED".into();
        order.status_message = Some("RMS: Margin exceeds, required 1,23,456.00, available 12,345.00 for entity account-AB1234 across exchange segment NSE equity END".into());
        order.exchange = "NSE".into();
        order.tradingsymbol = "INFY".into();
        order.transaction_type = "BUY".into();
        order.order_type = "LIMIT".into();
        order.product = "CNC".into();
        order.quantity = 10.0;
        let state = OrderDetailState {
            request: crate::tui::data::OrderHistoryRequest {
                order_id: order.order_id.clone(),
                seq: 1,
            },
            order,
            history: Some(Ok(Vec::new())),
            viewport: FormViewport::default(),
        };
        let app = test_app();
        for (w, h) in [(40, 24), (80, 24), (120, 35), (160, 45)] {
            let text = rendered_text(w, h, |frame| draw_order_detail(frame, &state, &app));
            assert!(
                text.contains("END"),
                "{w}x{h}: the reason tail is lost:\n{text}"
            );
        }
    }

    #[test]
    fn a_currency_order_keeps_four_decimals() {
        let mut order = crate::tui::data::test_models::order();
        order.exchange = "BCD".into();
        order.price = 83.1275;
        order.trigger_price = 83.1225;
        order.average_price = 83.125;
        let fields = super::order_fields(&order, false);
        for (label, value) in [
            ("Price", "83.1275"),
            ("Trigger", "83.1225"),
            ("Avg fill", "83.1250"),
        ] {
            assert!(
                fields.contains(&(label.to_string(), value.to_string())),
                "{label}: {fields:?}"
            );
        }
    }
}
