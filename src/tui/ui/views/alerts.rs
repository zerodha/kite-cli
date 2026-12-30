use super::alert_history::{draw_alert_history, history_height};
use super::book_state::state_body;
use super::headers::{alerts_header_sort, alerts_sort_targets};
use super::orders::mark_cell;
use super::table::{TableRows, record_header_hits, right_styled, selectable_table, sorted_title};
use crate::tui::app::{AlertsSort, App};
use crate::tui::data::Alert;
use crate::tui::format;
use crate::tui::ui;
use crate::tui::ui::columns::{self, FitCol, col, fit_constraints, fit_row, table_budget};
use crate::tui::ui::pane::{BookList, PaneHits};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table, Wrap};

const ALERT_NAME_MIN: u16 = 12;
const ALERT_NAME_MAX: u16 = 36;
const ALERT_SYM_MIN: u16 = 16;
const ALERT_SYM_MAX: u16 = 24;
const ALERT_STATUS_W: u16 = 8;
const ALERT_CREATED_W: u16 = 10;
const ALERT_COND_MIN: u16 = 11;
const ALERT_COND_MAX: u16 = 40;
const ALERT_REASON_MAX: u16 = 24;
const ALERT_TYPE_W: u16 = 6;

fn alert_cols(alerts: &[Alert], area_width: u16) -> [FitCol; 9] {
    let widest = |width: fn(&Alert) -> usize| -> u16 {
        u16::try_from(alerts.iter().map(width).max().unwrap_or(0)).unwrap_or(u16::MAX)
    };
    let condition_w =
        widest(|alert| format::display_width(&crate::tui::data::alert_condition(alert)))
            .clamp(ALERT_COND_MIN, ALERT_COND_MAX.max(ALERT_COND_MIN));
    let natural_reason_w = match widest(|alert| format::display_width(alert_reason(alert))) {
        0 => 0,
        width => width.clamp(6, ALERT_REASON_MAX),
    };
    let reason_w = natural_reason_w.min(
        table_budget(area_width)
            .saturating_sub(ALERT_NAME_MIN + 1)
            .max(6),
    );
    let triggered_w = widest(|alert| alert.alert_count.to_string().chars().count()).max(9);
    [
        col(3, 2),               // SEL, marked for deletion
        col(ALERT_NAME_MIN, 0),  // NAME, flexible, never dropped
        col(ALERT_SYM_MIN, 4),   // SYMBOL, the watched instrument
        col(condition_w, 3),     // CONDITION
        col(ALERT_STATUS_W, 5),  // STATUS
        col(reason_w, 1),        // REASON, why the service switched it off
        col(triggered_w, 6),     // TRIGGERED, alert_count
        col(ALERT_TYPE_W, 7),    // TYPE, SIMPLE / ATO with its order count
        col(ALERT_CREATED_W, 8), // CREATED
    ]
}

fn alert_disabled_reason(alert: &Alert) -> String {
    let reason = alert_reason(alert);
    if reason.is_empty() {
        return String::new();
    }
    format!("Trigger is disabled due to: '{reason}'. Modify and enable the alert.")
}

fn alert_reason(alert: &Alert) -> &str {
    alert.disabled_reason.as_deref().unwrap_or("").trim()
}

pub(super) const ALERT_LABELS: [(&str, bool); 9] = [
    ("SEL", false),
    ("NAME", false),
    ("SYMBOL", false),
    ("CONDITION", false),
    ("STATUS", false),
    ("REASON", false),
    ("TRIGGERED", true),
    ("TYPE", false),
    ("CREATED", false),
];

fn alerts_placeholder(alerts: Option<&[Alert]>) -> Option<(&'static str, Option<&'static str>)> {
    match alerts {
        None => Some(("Alerts not available yet", None)),
        Some([]) => Some(("No alerts", Some("a Set an alert"))),
        Some(_) => None,
    }
}

fn selected_alert_with_detail<'a>(
    alerts: &'a [Alert],
    list: &BookList<'_, AlertsSort>,
) -> Option<&'a Alert> {
    list.selected
        .and_then(|row| list.display.get(row))
        .and_then(|&natural| alerts.get(natural))
        .filter(|alert| {
            !alert_reason(alert).is_empty()
                || crate::tui::data::alert_basket_len(alert).is_some_and(|len| len > 0)
        })
}

const ALERT_BASKET_ROWS: usize = 5;
const ALERT_TABLE_ROWS: u16 = 4;

/// The panel's lines and its height within `rows`. It names fewer basket orders
/// when they don't all fit, so none is cut off.
fn fit_alert_detail(
    area_width: u16,
    rows: u16,
    alert: &Alert,
    privacy: bool,
) -> (Vec<Line<'static>>, u16) {
    let mut orders = ALERT_BASKET_ROWS;
    loop {
        let lines = alert_detail_lines(alert, privacy, orders);
        let height = alert_detail_height(area_width, &lines);
        if height <= rows || orders == 0 {
            return (lines, height);
        }
        orders -= 1;
    }
}

fn alert_detail_lines(alert: &Alert, privacy: bool, orders: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    if !alert_reason(alert).is_empty() {
        lines.push(Line::from(vec![
            Span::styled("Reason: ", format::bold()),
            Span::raw(alert_disabled_reason(alert)),
        ]));
    }
    let Some(basket) = alert.basket.as_ref().filter(|b| !b.items.is_empty()) else {
        return lines;
    };
    lines.push(Line::from(vec![
        Span::styled("Places on trigger: ", format::bold()),
        Span::styled(
            format!("{} order(s)", basket.items.len()),
            Style::default().fg(format::warning()),
        ),
    ]));
    for item in basket.items.iter().take(orders) {
        let mut params = item.params.clone();
        if privacy && let Some(quantity) = params.get_mut("quantity") {
            *quantity = format::MASK.into();
        }
        lines.push(Line::from(Span::raw(format!(
            "  {}  {}",
            if item.exchange.is_empty() {
                item.tradingsymbol.clone()
            } else {
                format!("{}:{}", item.exchange, item.tradingsymbol)
            },
            crate::tui::alerts::saved_order_parts(&params).join(" · "),
        ))));
    }
    if basket.items.len() > orders {
        lines.push(Line::from(Span::styled(
            format!("  … {} more, in e", basket.items.len() - orders),
            format::dim(),
        )));
    }
    lines
}

/// The rows the panel needs for `lines`, with its border.
fn alert_detail_height(area_width: u16, lines: &[Line<'_>]) -> u16 {
    let width = area_width.saturating_sub(2);
    lines
        .iter()
        .map(|line| super::super::modals::wrapped_rows(&line.to_string(), width))
        .fold(2, u16::saturating_add)
}

fn draw_alert_detail(frame: &mut Frame, area: Rect, alert: &Alert, lines: Vec<Line<'static>>) {
    let block = ui::panel(format!(" Selected alert · {} ", alert.name));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

const ALERT_SEL: usize = 0;
const ALERT_NAME: usize = 1;
const ALERT_SYMBOL: usize = 2;
const ALERT_REASON: usize = 5;
const ALERT_TYPE: usize = 7;

fn alert_row(
    app: &App,
    alert: &crate::tui::data::Alert,
    fit: &columns::ColumnFit,
    layout: &columns::TableLayout,
) -> Row<'static> {
    let name_w = layout.width(ALERT_NAME);
    let sym_w = layout.width(ALERT_SYMBOL);
    let enabled = crate::tui::data::alert_is_enabled(alert);
    let base = if enabled {
        Style::default()
    } else {
        format::dim()
    };
    let status_style = if enabled {
        Style::default().fg(format::up())
    } else {
        format::dim()
    };
    let warn = Style::default().fg(format::warning());
    fit_row(
        fit,
        &[
            &|| mark_cell(app.is_alert_marked(&alert.uuid)),
            &|| {
                Cell::from(Span::styled(
                    format::pad_or_clip(&alert.name, name_w as usize),
                    base,
                ))
            },
            &|| {
                Cell::from(Span::styled(
                    format::pad_or_clip(&crate::tui::data::alert_label(alert), sym_w as usize),
                    base,
                ))
            },
            &|| Cell::from(Span::styled(crate::tui::data::alert_condition(alert), base)),
            &|| {
                Cell::from(Span::styled(
                    if enabled { "enabled" } else { "disabled" },
                    status_style,
                ))
            },
            &|| {
                let reason = alert_reason(alert);
                Cell::from(Span::styled(
                    format::pad_or_clip(reason, layout.width(ALERT_REASON) as usize),
                    warn,
                ))
            },
            &|| {
                right_styled(
                    alert.alert_count.to_string(),
                    if alert.alert_count > 0 {
                        base
                    } else {
                        format::dim()
                    },
                )
            },
            &|| {
                let (label, style) = match crate::tui::data::alert_basket_len(alert) {
                    None if crate::tui::data::alert_is_ato(alert) => ("ATO ?".to_string(), warn),
                    None => ("SIMPLE".to_string(), base),
                    Some(0) => ("ATO 0".to_string(), warn),
                    Some(count) => (
                        format!("ATO {count}"),
                        if crate::tui::data::alert_is_enabled(alert) {
                            Style::default().fg(format::accent())
                        } else {
                            format::dim()
                        },
                    ),
                };
                Cell::from(Span::styled(
                    format::pad_or_clip(&label, layout.width(ALERT_TYPE) as usize),
                    style,
                ))
            },
            &|| {
                Cell::from(Span::styled(
                    alert.created_at.format("%Y-%m-%d").to_string(),
                    format::dim(),
                ))
            },
        ],
    )
}

pub fn draw_alerts_pane(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    list: &BookList<'_, AlertsSort>,
    hits: &PaneHits<'_>,
) {
    if let Some((headline, hint)) = alerts_placeholder(app.alerts_fetched()) {
        state_body(
            frame,
            area,
            list.panel("Alerts"),
            ui::MessageTone::Normal,
            headline,
            None,
            hint,
        );
        return;
    }
    let alerts = app.alert_list();

    let history = app.alert_history();
    let history_rows = history.map_or(0, |state| history_height(area.height, state));
    let detail_rows = area.height.saturating_sub(ALERT_TABLE_ROWS + history_rows);
    let detail = selected_alert_with_detail(alerts, list).map(|alert| {
        let (lines, height) = fit_alert_detail(area.width, detail_rows, alert, app.privacy);
        (alert, lines, height)
    });
    let [table_area, detail_area, history_area] = Layout::vertical([
        Constraint::Min(ALERT_TABLE_ROWS),
        Constraint::Length(detail.as_ref().map_or(0, |(_, _, height)| *height)),
        Constraint::Length(history_rows),
    ])
    .areas(area);

    let targets = alerts_sort_targets();
    let mut cols = columns::sort_floors(
        &alert_cols(alerts, table_area.width),
        &ALERT_LABELS,
        &targets.map(|(idx, _)| idx),
    );
    // The checkbox column costs nothing until an alert is marked.
    if app.books.alert_marks.is_empty() {
        cols[ALERT_SEL].width = 0;
    }
    let fit = columns::fit_columns(table_budget(table_area.width), 1, &cols);
    let layout = columns::spread(
        &fit,
        &cols,
        &[
            columns::text(
                ALERT_NAME,
                columns::widest(
                    alerts
                        .iter()
                        .map(|alert| format::display_width(&alert.name)),
                ),
                ALERT_NAME_MAX,
            ),
            columns::text(
                ALERT_SYMBOL,
                columns::widest(
                    alerts
                        .iter()
                        .map(|alert| format::display_width(&crate::tui::data::alert_label(alert))),
                ),
                ALERT_SYM_MAX,
            ),
        ],
    );

    let display = list.display;
    let rows: Vec<Row> = display
        .iter()
        .map(|&i| alert_row(app, &alerts[i], &fit, &layout))
        .collect();

    let (header, marked) =
        columns::fit_header_sorted(&fit, &layout, &ALERT_LABELS, alerts_header_sort(list.sort));
    let title = sorted_title("Alerts · Kite", list.sort.label(), marked);
    let table = Table::new(rows, fit_constraints(&fit, &layout))
        .header(header)
        .column_spacing(layout.spacing)
        .block(list.panel(&title));

    record_header_hits(hits, table_area, &fit, &layout, &cols, &targets);
    selectable_table(
        frame,
        table_area,
        table,
        &layout,
        TableRows {
            selected: list.selected,
            count: alerts.len(),
            viewport: Some(list.viewport),
        },
        hits,
    );

    if let Some((alert, lines, _)) = detail {
        draw_alert_detail(frame, detail_area, alert, lines);
    }
    if let Some(state) = history {
        draw_alert_history(frame, history_area, state, list.focus);
        hits.push(history_area, ui::HitAction::Text(ui::HitText::AlertHistory));
    }
}

#[cfg(test)]
mod alerts_tests {

    use super::super::draw_alerts;
    use super::{
        ALERT_LABELS, ALERT_NAME, ALERT_NAME_MAX, ALERT_REASON, ALERT_SEL, ALERT_SYM_MAX,
        ALERT_TYPE, ALERT_TYPE_W, alert_cols, alert_detail_height, alert_detail_lines,
        table_budget,
    };
    use crate::tui::app::App;
    use crate::tui::data::Alert;
    use crate::tui::notes::Pad;
    use crate::tui::settings::Settings;
    use crate::tui::ui::columns;
    use kiteconnect::KiteConnect;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    const WIDTHS: [u16; 5] = [60, 70, 80, 100, 200];

    fn test_app() -> App {
        let client = KiteConnect::builder("test-key")
            .access_token(kiteconnect::AccessToken::new("tok").unwrap())
            .build()
            .expect("dummy client builds");
        let (events_tx, _events_rx) = tokio::sync::mpsc::channel(8);
        App::new(
            client,
            events_tx,
            crate::tui::marketwatch::State::test_loaded(Vec::new()),
            Pad::default(),
            false,
            &Settings::default(),
        )
    }

    fn disabled_alert() -> Alert {
        {
            let mut row = crate::tui::data::test_models::alert();
            row.alert_type =
                serde_json::from_value(serde_json::json!("simple")).expect("alert_type");
            row.uuid = "u1".into();
            row.name = "NIFTY upper".into();
            row.status = serde_json::from_value(serde_json::json!("disabled")).expect("status");
            row.disabled_reason = Some("Corporate action".into());
            row.lhs_attribute = "LastTradedPrice".into();
            row.lhs_exchange = "INDICES".into();
            row.lhs_tradingsymbol = "NIFTY 50".into();
            row.operator = ">=".into();
            row.rhs_type = "constant".into();
            row.rhs_constant = 27_000.0;
            row.alert_count = 3;
            row.created_at = "2025-02-17T08:24:10".parse().expect("timestamp");
            row
        }
    }

    fn healthy_alert() -> Alert {
        {
            let mut row = disabled_alert();
            row.uuid = "u2".into();
            row.name = "gold dip".into();
            row.status = serde_json::from_value(serde_json::json!("enabled")).expect("status");
            row.disabled_reason = Some(String::new());
            row.alert_count = 0;
            row
        }
    }

    fn alerts_app() -> App {
        let mut app = test_app();
        app.set_alerts(vec![disabled_alert()]);
        app
    }

    fn rows_at(width: u16, app: &App) -> Vec<String> {
        rows_of(width, 8, |frame, area| draw_alerts(frame, area, app))
    }

    fn rows_of(
        width: u16,
        height: u16,
        draw: impl FnOnce(&mut ratatui::Frame, ratatui::layout::Rect),
    ) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| draw(frame, frame.area())).unwrap();
        let buffer = terminal.backend().buffer().clone();
        (0..height)
            .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
            .collect()
    }

    fn alert_cells() -> Vec<(&'static str, String)> {
        vec![
            ("SEL", "[ ]".to_string()),
            ("NAME", "NIFTY upper".to_string()),
            ("SYMBOL", "INDICES:NIFTY 50".to_string()),
            ("CONDITION", "Last price >= 27000".to_string()),
            ("STATUS", "disabled".to_string()),
            ("REASON", "Corporate action".to_string()),
            ("TRIGGERED", "3".to_string()),
            ("TYPE", "SIMPLE".to_string()),
            ("CREATED", "2025-02-17".to_string()),
        ]
    }

    #[test]
    fn the_detail_panel_has_room_to_say_how_many_orders_it_leaves_out() {
        for (orders, more) in [(5, None), (7, Some("… 2 more, in e"))] {
            let mut alert = healthy_alert();
            let mut basket = crate::tui::data::test_models::basket();
            basket.items = vec![crate::tui::data::test_models::basket_item(); orders];
            alert.basket = Some(basket);
            let mut app = test_app();
            app.set_alerts(vec![alert]);

            let rows = rows_of(100, 20, |frame, area| draw_alerts(frame, area, &app));
            let last = rows[18].trim_matches(['│', ' ']);
            match more {
                Some(more) => assert_eq!(last, more, "{rows:#?}"),
                None => assert!(last.starts_with("NSE:GOLDBEES"), "{rows:#?}"),
            }
        }
    }

    #[test]
    fn the_detail_panel_grows_when_a_basket_order_wraps() {
        for privacy in [false, true] {
            let mut alert = healthy_alert();
            let mut basket = crate::tui::data::test_models::basket();
            let mut item = crate::tui::data::test_models::basket_item();
            item.params["quantity"] = 1.into();
            basket.items = vec![item; 5];
            alert.basket = Some(basket);
            let mut app = test_app();
            app.privacy = privacy;
            app.set_alerts(vec![alert]);

            for width in 24..=100 {
                let rows = rows_of(width, 60, |frame, area| draw_alerts(frame, area, &app));
                let prices = rows
                    .iter()
                    .skip_while(|row| !row.contains("Selected alert"))
                    .map(|row| row.matches('@').count())
                    .sum::<usize>();
                assert_eq!(prices, 5, "privacy {privacy}, width {width}: {rows:#?}");
                let last = rows[58].trim_matches(['│', ' ']);
                assert!(!last.is_empty(), "width {width}: {rows:#?}");
            }
        }
    }

    #[test]
    fn a_short_pane_names_fewer_basket_orders_and_cuts_none() {
        let mut alert = healthy_alert();
        let mut basket = crate::tui::data::test_models::basket();
        basket.items = (1..=5)
            .map(|i| {
                let mut item = crate::tui::data::test_models::basket_item();
                item.tradingsymbol = "INFY".into();
                item.params["quantity"] = 1.into();
                item.params["price"] = (1500.25 + f64::from(i)).into();
                item
            })
            .collect();
        alert.basket = Some(basket);
        let mut app = test_app();
        app.set_alerts(vec![alert]);
        for privacy in [false, true] {
            app.privacy = privacy;
            for height in 10..=30 {
                let text =
                    rows_of(48, height, |frame, area| draw_alerts(frame, area, &app)).join("\n");
                let named = text.matches("NSE:INFY").count();
                let prices = (1..=5)
                    .filter(|i| text.contains(&(1500.25 + f64::from(*i)).to_string()))
                    .count();
                assert_eq!(prices, named, "privacy {privacy}, height {height}:\n{text}");
                let more = format!("… {} more, in e", 5 - named);
                assert_eq!(text.contains(&more), named < 5, "height {height}:\n{text}");
            }
        }
    }

    #[test]
    fn alert_columns_always_fit_at_full_width() {
        let alerts = [disabled_alert(), healthy_alert()];
        for area_width in 10..=200u16 {
            let cols = alert_cols(&alerts, area_width);
            let fit = columns::fit_columns(table_budget(area_width), 1, &cols);
            let layout = columns::spread(
                &fit,
                &cols,
                &[
                    columns::text(0, ALERT_NAME_MAX, ALERT_NAME_MAX),
                    columns::text(1, ALERT_SYM_MAX, ALERT_SYM_MAX),
                ],
            );
            let mut used = layout.inset;
            let mut count = 0u16;
            for idx in 0..cols.len() {
                if fit.shows(idx) {
                    used += layout.width(idx);
                    count += 1;
                }
            }
            used += count.saturating_sub(1) * layout.spacing;
            assert!(
                used <= table_budget(area_width) || count == 1,
                "width {area_width}: columns render {used} in {}",
                table_budget(area_width)
            );
        }
    }

    #[test]
    fn alert_cells_are_whole_or_absent_at_every_width() {
        let app = alerts_app();
        for width in 30..=200u16 {
            let rows = rows_at(width, &app);
            for (label, value) in alert_cells() {
                if value.chars().count() < 4 {
                    continue; // too short for a partial render to be detectable
                }
                let tail: String = value.chars().skip(2).collect();
                for (y, row) in rows.iter().enumerate().take(3).skip(1) {
                    assert!(
                        row.contains(&value) || !row.contains(&tail) || row.contains('…'),
                        "width {width} row {y}: {label} rendered only {tail:?}: {row:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn alert_header_and_data_agree_at_every_width() {
        let app = alerts_app();
        for width in WIDTHS {
            // The pane widens sortable columns for their arrow before it fits
            // them, and hides the checkbox while nothing is marked.
            let mut cols = columns::sort_floors(
                &alert_cols(&[disabled_alert()], width),
                &ALERT_LABELS,
                &super::alerts_sort_targets().map(|(idx, _)| idx),
            );
            cols[ALERT_SEL].width = 0;
            let rows = rows_at(width, &app);
            let header = &rows[1];
            let data = &rows[2];
            for (idx, (label, value)) in alert_cells().into_iter().enumerate() {
                let shown = cols[idx].width > 0 && fit_shows(&cols, width, idx);
                assert_eq!(
                    header.contains(label),
                    shown,
                    "width {width}: header/{label} disagrees with the fit: {header:?}"
                );
                if idx == ALERT_NAME {
                    continue; // the name ellipsises rather than disappearing
                }
                if shown {
                    let present = if idx == ALERT_REASON {
                        data.contains(&value)
                            || (data.contains("Trigger is disabled due to:") && data.contains('…'))
                    } else {
                        data.contains(&value)
                    };
                    assert!(
                        present,
                        "width {width}: data/{label} missing despite the fit: {data:?}"
                    );
                } else if idx != 4 {
                    assert!(
                        !data.contains(&value),
                        "width {width}: data/{label} present despite the fit: {data:?}"
                    );
                }
            }
        }
    }

    fn fit_shows(cols: &[super::FitCol], width: u16, idx: usize) -> bool {
        columns::fit_columns(table_budget(width), 1, cols).shows(idx)
    }

    #[test]
    fn a_disabled_reason_is_reachable_at_every_tested_width() {
        let app = alerts_app();
        for width in WIDTHS {
            let rows = rows_at(width, &app);
            let data = &rows[2];
            assert!(
                data.contains("Corporate"),
                "width {width} lost the disabled reason entirely: {data:?}"
            );
            assert!(
                rows[1].contains("REASON"),
                "width {width} drew a reason under no REASON header: {:?}",
                rows[1]
            );
        }
    }

    #[test]
    fn a_wide_alert_table_shows_kites_disabled_reason_in_full() {
        let reason = "The instrument used in this expression is not valid.";
        let mut alert = disabled_alert();
        alert.disabled_reason = Some(reason.to_string());
        let mut app = test_app();
        app.set_alerts(vec![alert]);

        let rendered = rows_at(280, &app).join("\n");
        assert!(
            rendered.contains(&format!(
                "Trigger is disabled due to: '{reason}'. Modify and enable the alert."
            )),
            "{rendered}"
        );
    }

    #[test]
    fn alert_detail_height_counts_word_wrap_at_the_actual_width() {
        let mut alert = disabled_alert();
        alert.disabled_reason = Some("one two three four five six seven".to_string());
        let width = 30;
        let reason = format!(
            "Reason: Trigger is disabled due to: '{}'. Modify and enable the alert.",
            alert.disabled_reason.as_deref().unwrap_or("")
        );
        assert_eq!(
            alert_detail_height(width, &alert_detail_lines(&alert, false, 5)),
            2 + super::super::super::modals::wrapped_rows(&reason, width - 2)
        );
    }

    #[test]
    fn alert_detail_reaches_the_final_sentence_after_word_wrap() {
        let mut alert = disabled_alert();
        alert.disabled_reason =
            Some("alpha beta gamma delta epsilon zeta eta theta iota kappa lambda".to_string());
        let mut app = test_app();
        app.set_alerts(vec![alert]);
        let rows = rows_of(60, 30, |frame, area| draw_alerts(frame, area, &app));
        let rendered = rows.join("\n");
        assert!(
            rendered.contains("Modify") && rendered.contains("enable the alert."),
            "detail sentence was clipped:\n{rendered}"
        );
    }

    #[test]
    fn alerts_table_labels_trigger_count_and_both_alert_types() {
        let mut ato = healthy_alert();
        ato.alert_type = kiteconnect::AlertType::Ato;
        let mut app = test_app();
        app.set_alerts(vec![disabled_alert(), ato]);

        let rows = rows_at(200, &app);
        assert!(rows[1].contains("TRIGGERED"), "{:?}", rows[1]);
        assert!(rows[1].contains("TYPE"), "{:?}", rows[1]);
        let rendered = rows.join("\n");
        assert!(rendered.contains("SIMPLE"), "{rendered}");
        assert!(rendered.contains("ATO"), "{rendered}");
    }

    #[test]
    fn alert_columns_no_row_can_fill_cost_nothing() {
        let healthy = [healthy_alert()];
        let cols = alert_cols(&healthy, 200);
        assert_eq!(
            cols[ALERT_REASON].width, 0,
            "nothing is disabled, so no reason column"
        );
        assert_eq!(cols[ALERT_TYPE].width, ALERT_TYPE_W);

        let sick = [disabled_alert(), {
            let mut row = healthy_alert();
            row.alert_type = serde_json::from_value(serde_json::json!("ato")).expect("alert_type");
            row
        }];
        let cols = alert_cols(&sick, 200);
        assert!(cols[ALERT_REASON].width > 0);
        assert_eq!(cols[ALERT_TYPE].width, ALERT_TYPE_W);
    }

    #[test]
    fn alert_column_priorities_are_unique_and_rooted_at_zero() {
        let cols = alert_cols(&[disabled_alert()], 200);
        let mut priorities: Vec<u8> = cols.iter().map(|c| c.priority).collect();
        priorities.sort_unstable();
        assert_eq!(
            priorities,
            (0..u8::try_from(cols.len()).unwrap()).collect::<Vec<u8>>()
        );
        assert_eq!(ALERT_LABELS.len(), cols.len());
    }

    #[test]
    fn alert_columns_drop_in_priority_order() {
        let alerts = [disabled_alert()];
        let shown = |width: u16| -> Vec<&'static str> {
            let cols = alert_cols(&alerts, width);
            let fit = columns::fit_columns(table_budget(width), 1, &cols);
            ALERT_LABELS
                .iter()
                .enumerate()
                .filter(|(idx, _)| fit.shows(*idx) && cols[*idx].width > 0)
                .map(|(_, (label, _))| *label)
                .collect()
        };
        let mut previous = shown(200);
        assert!(previous.contains(&"CREATED"), "all columns at 200");
        let mut dropped: Vec<&str> = Vec::new();
        for width in (10..200).rev() {
            let now = shown(width);
            for label in &now {
                assert!(
                    previous.contains(label),
                    "{label} reappeared at width {width}"
                );
            }
            for label in previous.iter().filter(|l| !now.contains(l)) {
                dropped.push(label);
            }
            previous = now;
        }
        assert_eq!(
            dropped,
            vec![
                "CREATED",
                "TYPE",
                "TRIGGERED",
                "STATUS",
                "SYMBOL",
                "CONDITION",
                "SEL",
                "REASON"
            ]
        );
        assert_eq!(previous, vec!["NAME"], "the name always survives");
    }

    #[test]
    fn long_names_and_symbols_clip_with_an_ellipsis() {
        let mut app = test_app();
        app.set_alerts(vec![{
            let mut row = healthy_alert();
            row.name = "a very long label the user typed on kite web".into();
            row.lhs_tradingsymbol = "NIFTY NEXT 50".into();
            row
        }]);
        for width in 40..=200u16 {
            let data = rows_at(width, &app)[2].clone();
            assert!(
                data.contains("a very long label the user typed on kite web") || data.contains('…'),
                "width {width} cut a cell with no ellipsis: {data:?}"
            );
        }
    }
}
