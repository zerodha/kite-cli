use super::book_state::loaded;
use super::headers::{gtt_header_sort, gtt_sort_targets};
use super::orders::mark_cell;
use super::table::{
    TableRows, record_header_hits, right, selectable_table, sorted_title, symbol_cell, symbol_cells,
};
use crate::tui::app::{App, GttSort};
use crate::tui::data::Gtt;
use crate::tui::format;
use crate::tui::ui::columns::{self, FitCol, col, fit_constraints, fit_row, table_budget};
use crate::tui::ui::pane::{BookList, PaneHits};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Row, Table};

fn gtt_type_label(gtt: &Gtt) -> &str {
    match gtt.trigger_type.as_str() {
        "single" => "Single",
        "two-leg" => "OCO",
        "trailing" => {
            if gtt.orders.len() >= 2 || gtt.condition.trigger_values.len() >= 2 {
                "Trailing OCO"
            } else {
                "Trailing single"
            }
        }
        "trailing-two-leg" => "Trailing OCO",
        other => other,
    }
}

fn gtt_triggers(gtt: &Gtt) -> String {
    gtt.condition
        .trigger_values
        .iter()
        .map(|value| format::exchange_price(*value, &gtt.condition.exchange))
        .collect::<Vec<_>>()
        .join(" / ")
}

const GTT_SYM_MIN: u16 = 12;
const GTT_SYM_MAX: u16 = 40;

pub(super) const GTT_COLS: [FitCol; 9] = [
    col(3, 2),           // SEL
    col(10, 7),          // ID
    col(GTT_SYM_MIN, 0), // SYMBOL
    col(15, 6),          // TYPE
    col(16, 1),          // TRIGGER
    col(10, 3),          // LTP
    col(10, 4),          // STATUS
    col(22, 5),          // ORDER
    col(11, 8),          // CREATED
];

pub(super) const GTT_LABELS: [(&str, bool); 9] = [
    ("SEL", false),
    ("ID", false),
    ("SYMBOL", false),
    ("TYPE", false),
    ("TRIGGER", true),
    ("LTP", true),
    ("STATUS", false),
    ("ORDER", false),
    ("CREATED", false),
];

const GTT_SEL: usize = 0;
const GTT_SYMBOL: usize = 2;
const GTT_TRIGGER: usize = 4;
const GTT_LTP: usize = 5;
const GTT_ORDER: usize = 7;

fn ltp_cell(app: &App, gtt: &Gtt) -> String {
    app.gtt_ltp(gtt).map_or_else(
        || ".".to_string(),
        |price| format::exchange_price(price, &gtt.condition.exchange),
    )
}

fn order_cell(gtt: &Gtt, privacy: bool, side: Style) -> Line<'static> {
    if gtt.orders.is_empty() {
        return Line::styled(".", side);
    }
    let mut spans = Vec::new();
    for (idx, order) in gtt.orders.iter().enumerate() {
        if idx > 0 {
            spans.push(Span::styled(" / ", side));
        }
        spans.push(Span::styled(format!("{} ", order.transaction_type), side));
        spans.push(if privacy {
            Span::styled(format::MASK, format::dim())
        } else {
            Span::styled(order.quantity.to_string(), side)
        });
        let price = format::exchange_price(order.price, &gtt.condition.exchange);
        spans.push(Span::styled(format!(" @ {price}"), side));
    }
    Line::from(spans)
}

/// The GTT columns, each wide enough for every row it shows. The checkbox
/// column costs nothing until a trigger is marked.
fn gtt_columns(app: &App, gtts: &[Gtt], marking: bool, sortable: &[usize]) -> Vec<FitCol> {
    let mut cols = columns::sort_floors(&GTT_COLS, &GTT_LABELS, sortable);
    if !marking {
        cols[GTT_SEL].width = 0;
    }
    columns::floor_to_cells(
        &mut cols,
        GTT_TRIGGER,
        gtts.iter().map(|gtt| gtt_triggers(gtt).len()),
    );
    columns::floor_to_cells(
        &mut cols,
        GTT_LTP,
        gtts.iter().map(|gtt| ltp_cell(app, gtt).len()),
    );
    columns::floor_to_cells(
        &mut cols,
        GTT_ORDER,
        gtts.iter()
            .map(|gtt| order_cell(gtt, app.privacy, Style::default()).width()),
    );
    cols
}

pub fn draw_gtts_pane(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    list: &BookList<'_, GttSort>,
    hits: &PaneHits<'_>,
) {
    let Some(gtts) = loaded(
        frame,
        area,
        "GTT",
        app.gtts.as_deref(),
        "No GTT triggers",
        list.focus,
    ) else {
        return;
    };

    let targets = gtt_sort_targets();
    let cols = gtt_columns(
        app,
        gtts,
        !app.books.gtt_marks.is_empty(),
        &targets.map(|(idx, _)| idx),
    );
    let fit = columns::fit_columns(table_budget(area.width), 1, &cols);
    let layout = columns::spread(
        &fit,
        &cols,
        &[columns::text(
            GTT_SYMBOL,
            columns::widest(
                gtts.iter()
                    .map(|gtt| symbol_cells(&gtt.condition.exchange, &gtt.condition.tradingsymbol)),
            ),
            GTT_SYM_MAX,
        )],
    );
    let sym_w = layout.width(GTT_SYMBOL);

    let display = list.display;
    let rows: Vec<Row> = display
        .iter()
        .map(|&i| {
            let gtt = &gtts[i];
            let side_style = match gtt.orders.first().map(|o| o.transaction_type.as_str()) {
                Some("BUY") => Style::default().fg(format::up()),
                Some("SELL") => Style::default().fg(format::down()),
                _ => Style::default(),
            };
            let status_style = match gtt.status.as_str() {
                "active" => Style::default().fg(format::up()),
                "triggered" => Style::default().fg(format::warning()),
                _ => format::dim(),
            };
            let created = || {
                gtt.created_at
                    .map(|date| date.format("%Y-%m-%d").to_string())
                    .unwrap_or_default()
            };
            fit_row(
                &fit,
                &[
                    &|| mark_cell(app.is_gtt_marked(gtt.id)),
                    &|| Cell::from(Span::styled(gtt.id.to_string(), format::dim())),
                    &|| symbol_cell(&gtt.condition.exchange, &gtt.condition.tradingsymbol, sym_w),
                    &|| Cell::from(Span::styled(gtt_type_label(gtt).to_string(), format::dim())),
                    &|| right(gtt_triggers(gtt)),
                    &|| right(ltp_cell(app, gtt)),
                    &|| Cell::from(Span::styled(gtt.status.clone(), status_style)),
                    &|| Cell::from(order_cell(gtt, app.privacy, side_style)),
                    &|| Cell::from(Span::styled(created(), format::dim())),
                ],
            )
        })
        .collect();

    let (header, marked) =
        columns::fit_header_sorted(&fit, &layout, &GTT_LABELS, gtt_header_sort(list.sort));
    let title = sorted_title("GTT Triggers", list.sort.label(), marked);
    let table = Table::new(rows, fit_constraints(&fit, &layout))
        .header(header)
        .column_spacing(layout.spacing)
        .block(list.panel(&title));

    record_header_hits(hits, area, &fit, &layout, &cols, &targets);
    selectable_table(
        frame,
        area,
        table,
        &layout,
        TableRows {
            selected: list.selected,
            count: gtts.len(),
            viewport: Some(list.viewport),
        },
        hits,
    );
}

#[cfg(test)]
mod gtt_tests {
    use super::{GTT_COLS, GTT_SYM_MAX, gtt_type_label, table_budget};
    use crate::tui::data::{DataEvent, Gtt};
    use crate::tui::event::AppEvent;
    use crate::tui::settings;
    use crate::tui::ui::columns;
    use kiteconnect::GttOrder;
    use kiteconnect::ticker::{Tick, TickerEvent};
    use ratatui::style::Style;

    fn shown(area_width: u16) -> Vec<&'static str> {
        let fit = columns::fit_columns(table_budget(area_width), 1, &GTT_COLS);
        super::GTT_LABELS
            .iter()
            .enumerate()
            .filter(|(idx, _)| fit.shows(*idx))
            .map(|(_, (label, _))| *label)
            .collect()
    }

    #[test]
    fn gtt_keeps_symbol_trigger_and_ltp_at_eighty_columns() {
        let shown = shown(80);
        for label in ["SYMBOL", "TRIGGER", "LTP", "STATUS"] {
            assert!(shown.contains(&label), "{label} missing at 80: {shown:?}");
        }
    }

    #[test]
    fn gtt_symbol_can_expand_to_a_full_derivative_contract() {
        assert!(
            GTT_SYM_MAX as usize >= "NFO:NIFTY26AUG24000CE".chars().count(),
            "wide GTT tables must not ellipsise ordinary derivative symbols"
        );
    }

    #[test]
    fn gtt_columns_drop_in_priority_order() {
        let mut previous: Vec<&str> = shown(200);
        assert_eq!(previous.len(), GTT_COLS.len(), "all columns at 200");
        let mut dropped: Vec<&str> = Vec::new();
        for width in (10..200).rev() {
            let shown = shown(width);
            for label in &shown {
                assert!(
                    previous.contains(label),
                    "{label} reappeared at width {width}"
                );
            }
            for label in previous.iter().filter(|l| !shown.contains(l)) {
                dropped.push(label);
            }
            previous = shown;
        }
        assert_eq!(
            dropped,
            vec![
                "CREATED", "ID", "TYPE", "ORDER", "STATUS", "LTP", "SEL", "TRIGGER"
            ]
        );
        assert_eq!(previous, vec!["SYMBOL"], "the symbol always survives");
    }

    fn gtt(trigger_type: &str, orders: Vec<GttOrder>, trigger_values: Vec<f64>) -> Gtt {
        {
            let mut row = crate::tui::data::test_models::gtt();
            row.id = 1;
            row.trigger_type = trigger_type.to_string();
            row.status = "active".to_string();
            row.created_at = (String::new()).replace(' ', "T").parse().ok();
            row.condition = {
                let mut row = crate::tui::data::test_models::gtt_condition();
                row.exchange = "NSE".to_string();
                row.tradingsymbol = "INFY".to_string();
                row.trigger_values = trigger_values;
                row.last_price = 1500.0;
                row.trailing_points = Vec::new();
                row
            };
            row.orders = orders;
            row
        }
    }

    fn order() -> GttOrder {
        {
            let mut row = crate::tui::data::test_models::gtt_order();
            row.transaction_type = "SELL".to_string();
            row.quantity = f64::from(1);
            row.price = 1490.0;
            row.product = "CNC".to_string();
            row
        }
    }

    #[test]
    fn known_types() {
        assert_eq!(
            gtt_type_label(&gtt("single", vec![order()], vec![700.0])),
            "Single"
        );
        assert_eq!(
            gtt_type_label(&gtt("two-leg", vec![order()], vec![700.0])),
            "OCO"
        );
        assert_eq!(
            gtt_type_label(&gtt("trailing-two-leg", vec![order()], vec![700.0])),
            "Trailing OCO"
        );
    }

    #[test]
    fn trailing_disambiguates_single_vs_oco() {
        assert_eq!(
            gtt_type_label(&gtt("trailing", vec![order()], vec![700.0])),
            "Trailing single"
        );
        assert_eq!(
            gtt_type_label(&gtt("trailing", vec![order(), order()], vec![700.0])),
            "Trailing OCO"
        );
        assert_eq!(
            gtt_type_label(&gtt("trailing", vec![order()], vec![700.0, 800.0])),
            "Trailing OCO"
        );
    }

    #[test]
    fn the_order_cell_names_every_leg_with_its_own_quantity() {
        let leg = |quantity: f64, price: f64| {
            let mut row = order();
            row.quantity = quantity;
            row.price = price;
            row
        };
        let oco = gtt(
            "two-leg",
            vec![leg(100.0, 995.0), leg(50.0, 1155.0)],
            vec![1000.0, 1150.0],
        );
        assert_eq!(
            super::order_cell(&oco, false, Style::default()).to_string(),
            "SELL 100 @ 995.00 / SELL 50 @ 1,155.00"
        );
        let _guard = settings::theme_guard(settings::Theme::DEFAULT);
        let side = Style::default().fg(crate::tui::format::down());
        let hidden = super::order_cell(&oco, true, side);
        assert_eq!(
            hidden.to_string(),
            "SELL ••••• @ 995.00 / SELL ••••• @ 1,155.00"
        );
        assert_eq!(hidden.spans[0].style, side);
        assert_eq!(hidden.spans[1].style, crate::tui::format::dim());
        assert_eq!(
            super::order_cell(&gtt("single", vec![], vec![700.0]), false, Style::default())
                .to_string(),
            "."
        );
    }

    #[test]
    fn a_currency_gtt_keeps_four_decimals() {
        let mut leg = order();
        leg.quantity = 1.0;
        leg.price = 83.1225;
        let mut row = gtt("single", vec![leg], vec![83.1275]);
        row.condition.exchange = "CDS".into();
        assert_eq!(super::gtt_triggers(&row), "83.1275");
        assert_eq!(
            super::order_cell(&row, false, Style::default()).to_string(),
            "SELL 1 @ 83.1225"
        );
    }

    #[test]
    fn unknown_passes_through() {
        assert_eq!(
            gtt_type_label(&gtt("bracket", vec![order()], vec![700.0])),
            "bracket"
        );
    }

    #[test]
    fn six_digit_triggers_ltp_and_both_legs_are_drawn_whole() {
        let client = kiteconnect::KiteConnect::builder("test-key")
            .access_token(kiteconnect::AccessToken::new("tok").unwrap())
            .build()
            .expect("dummy client builds");
        let (events_tx, _events_rx) = tokio::sync::mpsc::channel(8);
        let mut app = crate::tui::app::App::new(
            client,
            events_tx,
            crate::tui::marketwatch::State::test_loaded(Vec::new()),
            crate::tui::notes::Pad::default(),
            false,
            &crate::tui::settings::Settings::default(),
        );
        let mut target = order();
        target.quantity = 2.0;
        target.price = 138_650.0;
        let mut row = gtt("two-leg", vec![order(), target], vec![113_436.0, 138_644.0]);
        row.condition.tradingsymbol = "MRF".into();
        app.list_contracts_for_test(&[("NSE", "MRF", 582_913)]);
        app.on_event(AppEvent::Data(DataEvent::Gtts(Ok(vec![row]))));
        let mut tick = Tick::default();
        tick.instrument_token = 582_913;
        tick.last_price = Some(126_040.0);
        app.on_event(AppEvent::Ws(TickerEvent::Ticks(vec![tick])));
        let width = 160;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 6)).unwrap();
        terminal
            .draw(|frame| super::super::draw_gtts(frame, frame.area(), &app))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let row: String = (0..width).map(|x| buffer[(x, 2)].symbol()).collect();
        assert!(row.contains("1,13,436.00 / 1,38,644.00"), "{row:?}");
        assert!(row.contains("1,26,040.00"), "{row:?}");
        assert!(
            row.contains("SELL 1 @ 1,490.00 / SELL 2 @ 1,38,650.00"),
            "{row:?}"
        );
    }
}
