use super::book_state::loaded;
use super::headers::{positions_header_sort, positions_sort_targets};
use super::inline_chart::{chart_split, draw_chart_panel};
use super::table::{
    TableRows, draw_table, record_header_hits, right, right_styled, sorted_title, symbol_cell,
    symbol_cells,
};
use crate::tui::app::{App, PositionsSort};
use crate::tui::data::{Position, position_has_pnl, position_live_day_pnl, position_live_pnl};
use crate::tui::format;
use crate::tui::ui::columns::{self, FitCol, col, fit_constraints, fit_row, table_budget};
use crate::tui::ui::pane::{BookList, InlineChartInput, PaneHits};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table};

pub(super) struct PositionsSummary {
    pub(super) total: f64,
    pub(super) day: f64,
    pub(super) realized: f64,
    pub(super) unrealized: f64,
    pub(super) open: usize,
    pub(super) total_count: usize,
}

fn positions_summary(positions: &[Position], ltp: impl Fn(u32) -> Option<f64>) -> PositionsSummary {
    let mut summary = PositionsSummary {
        total: 0.0,
        day: 0.0,
        realized: 0.0,
        unrealized: 0.0,
        open: 0,
        total_count: positions.len(),
    };
    for position in positions {
        if !crate::tui::data::position_has_pnl(position) {
            summary.open += 1;
            continue;
        }
        let live_ltp = ltp(position.instrument_token);
        let live_pnl = crate::tui::data::position_live_pnl(position, live_ltp);
        summary.total += live_pnl;
        summary.day += crate::tui::data::position_live_day_pnl(position, live_ltp);
        // Kite leaves `realised` at zero for positions squared off today, so a
        // flat position's whole P&L is booked.
        if position.quantity == 0 {
            summary.realized += live_pnl;
        } else {
            summary.realized += position.realised;
            summary.unrealized += live_pnl - position.realised;
            summary.open += 1;
        }
    }
    summary
}

fn signed_inr(value: f64) -> String {
    if value >= 0.0 {
        format!("+{}", format::inr(value))
    } else {
        format::inr(value)
    }
}

pub(super) fn positions_summary_spans(
    summary: &PositionsSummary,
    width: u16,
) -> Vec<Span<'static>> {
    let segments = [
        ("  Positions P&L ", signed_inr(summary.total), summary.total),
        (
            "   ·   realized ",
            signed_inr(summary.realized),
            summary.realized,
        ),
        (
            "  ·  unrealized ",
            signed_inr(summary.unrealized),
            summary.unrealized,
        ),
        ("  ·  day ", signed_inr(summary.day), summary.day),
    ];
    let counts = format!(
        "   ·   {} open / {} total",
        summary.open, summary.total_count
    );
    let width_of = |label: &str, value: &str| -> u16 {
        u16::try_from(label.chars().count() + value.chars().count()).unwrap_or(u16::MAX)
    };
    let fit = columns::fit_columns(
        width,
        0,
        &[
            col(width_of(segments[0].0, &segments[0].1), 0), // P&L total
            col(width_of(segments[1].0, &segments[1].1), 2), // realized
            col(width_of(segments[2].0, &segments[2].1), 1), // unrealized
            col(width_of(segments[3].0, &segments[3].1), 4), // day
            col(u16::try_from(counts.chars().count()).unwrap_or(u16::MAX), 3), // counts
        ],
    );

    let mut spans: Vec<Span<'static>> = Vec::new();
    for (idx, (label, value, amount)) in segments.into_iter().enumerate() {
        if fit.shows(idx) {
            spans.push(Span::styled(label.to_string(), format::dim()));
            spans.push(Span::styled(value, format::change_style(amount)));
        }
    }
    if fit.shows(4) {
        spans.push(Span::styled(counts, format::dim()));
    }
    spans
}

const POS_SYM_MIN: u16 = 10;
const POS_SYM_MAX: u16 = 24;
const POS_PNL_W: u16 = 12;
/// The P&L column. DAY P&L follows it.
const POS_PNL: usize = 5;

pub(super) const POS_COLS: [FitCol; 8] = [
    col(POS_SYM_MIN, 0), // SYMBOL
    col(6, 6),           // PROD
    col(7, 3),           // QTY
    col(11, 5),          // AVG
    col(11, 2),          // LTP
    col(POS_PNL_W, 1),   // P&L
    col(POS_PNL_W, 7),   // DAY P&L
    col(8, 4),           // CHG%
];

pub(super) const POS_LABELS: [(&str, bool); 8] = [
    ("SYMBOL", false),
    ("PROD", false),
    ("QTY", true),
    ("AVG", true),
    ("LTP", true),
    ("P&L", true),
    ("DAY P&L", true),
    ("CHG%", true),
];

fn position_row(
    app: &App,
    position: &Position,
    fit: &columns::ColumnFit,
    sym_w: u16,
) -> Row<'static> {
    let live_ltp = app.live_ltp(position.instrument_token);
    let pnl = position_live_pnl(position, live_ltp);
    let day_pnl = position_live_day_pnl(position, live_ltp);
    let ltp = live_ltp.unwrap_or(position.last_price);
    let chg_pct = crate::tui::data::position_change_pct(position, ltp);
    let closed = position.quantity == 0;
    let qty_style = if closed {
        format::dim()
    } else {
        Style::default()
    };
    let has_pnl = position_has_pnl(position);
    let money = |amount: f64| {
        let style = if closed {
            format::dim()
        } else {
            format::change_style(amount)
        };
        money_cell(has_pnl.then_some(amount), style)
    };
    fit_row(
        fit,
        &[
            &|| {
                let cell = symbol_cell(&position.exchange, &position.tradingsymbol, sym_w);
                if closed {
                    cell.style(format::dim())
                } else {
                    cell
                }
            },
            &|| Cell::from(Span::styled(position.product.clone(), format::dim())),
            &|| right_styled(position.quantity.to_string(), qty_style),
            &|| right(format::price(position.average_price)),
            &|| right(format::price(ltp)),
            &|| money(pnl),
            &|| money(day_pnl),
            &|| {
                right_styled(
                    chg_pct.map_or_else(|| ".".into(), format::fit_percent),
                    chg_pct.map(format::change_style).unwrap_or_default(),
                )
            },
        ],
    )
}

fn money_cell(amount: Option<f64>, style: Style) -> Cell<'static> {
    amount.map_or_else(
        || right_styled("N/A", format::dim()),
        |amount| {
            right_styled(
                format::fit_money(amount, &format::signed_price(amount), POS_PNL_W as usize),
                style,
            )
        },
    )
}

/// A group's header. Its label spans the columns before P&L, and its totals
/// sit under the columns they add up.
fn group_row(
    app: &App,
    label: &str,
    positions: &[Position],
    members: &[usize],
    fit: &columns::ColumnFit,
    layout: &columns::TableLayout,
) -> Row<'static> {
    let totals = members
        .iter()
        .map(|&i| &positions[i])
        .filter(|position| position_has_pnl(position))
        .map(|position| {
            let ltp = app.live_ltp(position.instrument_token);
            (
                position_live_pnl(position, ltp),
                position_live_day_pnl(position, ltp),
            )
        })
        .reduce(|(pnl, day), (row_pnl, row_day)| (pnl + row_pnl, day + row_day));

    let spanned: Vec<u16> = (0..POS_PNL)
        .filter(|&idx| fit.shows(idx))
        .map(|idx| layout.width(idx))
        .collect();
    let span = u16::try_from(spanned.len()).unwrap_or(u16::MAX);
    let width = spanned.iter().sum::<u16>() + layout.spacing * span.saturating_sub(1);
    let prefix = if app.positions_collapsed() {
        "▸ "
    } else {
        ""
    };
    let count = format!(" ({})", members.len());
    let room = usize::from(width)
        .saturating_sub(count.len())
        .saturating_sub(format::display_width(prefix));
    let label = if format::display_width(label) > room {
        format!("{prefix}{}", format::pad_or_clip(label, room))
    } else {
        format!("{prefix}{label}")
    };
    let mut cells = vec![
        Cell::from(Line::from(vec![
            Span::styled(label, format::bold()),
            Span::styled(count, format::dim()),
        ]))
        .column_span(span),
    ];
    let total = |amount: Option<f64>| {
        let style = amount.map(format::change_style).unwrap_or_default();
        money_cell(amount, style.add_modifier(Modifier::BOLD))
    };
    if fit.shows(POS_PNL) {
        cells.push(total(totals.map(|(pnl, _)| pnl)));
    }
    if fit.shows(POS_PNL + 1) {
        cells.push(total(totals.map(|(_, day)| day)));
    }
    Row::new(cells)
}

/// A group's positions in the drawn table. `list` rows count positions only,
/// as the cursor does; `drawn` rows count the headers too.
struct GroupRows {
    list: usize,
    drawn: usize,
    len: usize,
    /// Whether the positions are drawn, and not only the header.
    open: bool,
    /// 1 when a header is drawn above the positions, else 0.
    headed: usize,
}

/// The table's rows: every position in `display` order, with a header above
/// each group while the table is grouped.
fn grouped_rows(
    app: &App,
    positions: &[Position],
    display: &[usize],
    fit: &columns::ColumnFit,
    layout: &columns::TableLayout,
) -> (Vec<Row<'static>>, Vec<GroupRows>) {
    let sym_w = layout.width(0);
    let mut rows = Vec::with_capacity(display.len());
    let mut groups = Vec::new();
    let mut list = 0;
    let position_groups = &app.position_groups;
    let open = !app.positions_collapsed();
    for members in display.chunk_by(|&a, &b| position_groups.of(a) == position_groups.of(b)) {
        let group = position_groups.of(members[0]);
        if let Some(group) = group {
            let label = position_groups.label(group);
            rows.push(group_row(app, label, positions, members, fit, layout));
        }
        groups.push(GroupRows {
            list,
            drawn: rows.len(),
            len: members.len(),
            open,
            headed: usize::from(group.is_some()),
        });
        if open {
            rows.extend(
                members
                    .iter()
                    .map(|&i| position_row(app, &positions[i], fit, sym_w)),
            );
        }
        list += members.len();
    }
    (rows, groups)
}

/// Records click targets for the positions drawn in `rect`, whose first row is
/// row `offset` of the table. A header gets none, so a click on one cannot pick
/// a position. In a collapsed table a click on a header picks its group.
fn push_group_hits(hits: &PaneHits<'_>, rect: Rect, offset: usize, groups: &[GroupRows]) {
    let cells = |rows: usize| u16::try_from(rows).unwrap_or(u16::MAX);
    let bottom = offset + usize::from(rect.height);
    for group in groups {
        let (first, len) = if group.open {
            (group.drawn, group.len)
        } else {
            (group.drawn - group.headed, group.headed)
        };
        let from = first.max(offset);
        let to = (first + len).min(bottom);
        if from < to {
            hits.push_rows(
                Rect {
                    y: rect.y + cells(from - offset),
                    height: cells(to - from),
                    ..rect
                },
                group.list + from - first,
            );
        }
    }
}

pub fn draw_positions_pane(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    list: &BookList<'_, PositionsSort>,
    chart: &InlineChartInput<'_>,
    hits: &PaneHits<'_>,
) {
    let Some(positions) = loaded(
        frame,
        area,
        "Positions",
        app.positions
            .as_ref()
            .map(|positions| positions.net.as_slice()),
        "No positions today",
        list.focus,
    ) else {
        return;
    };

    let split = chart_split(area, &app.splits, chart.open);
    let (content_area, chart_area) = (split.table, split.chart);
    let summary = positions_summary(positions, |token| app.live_ltp(token));
    let summary_line = Line::from(positions_summary_spans(&summary, content_area.width));
    let [summary_area, table_area] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(content_area);
    frame.render_widget(Paragraph::new(summary_line), summary_area);

    let targets = positions_sort_targets();
    let cols = columns::sort_floors(&POS_COLS, &POS_LABELS, &targets.map(|(idx, _)| idx));
    let fit = columns::fit_columns(table_budget(table_area.width), 1, &cols);
    let layout = columns::spread(
        &fit,
        &cols,
        &[columns::text(
            0,
            columns::widest(
                positions
                    .iter()
                    .map(|position| symbol_cells(&position.exchange, &position.tradingsymbol)),
            ),
            POS_SYM_MAX,
        )],
    );
    let (rows, groups) = grouped_rows(app, positions, list.display, &fit, &layout);
    let selected = list.selected.and_then(|selected| {
        let group = groups
            .iter()
            .find(|group| selected < group.list + group.len)?;
        if !group.open {
            return Some(group.drawn - group.headed);
        }
        let row = group.drawn + selected - group.list;
        if selected == group.list {
            // Scrolling up to a group's first position shows its header.
            let top = list.viewport.get().min(row - group.headed);
            list.viewport.set(top);
        }
        Some(row)
    });

    let count = rows.len();
    let (header, marked) =
        columns::fit_header_sorted(&fit, &layout, &POS_LABELS, positions_header_sort(list.sort));
    let name = app.positions_grouping_label().map_or_else(
        || "Positions".into(),
        |label| format!("Positions · {label}"),
    );
    let title = sorted_title(&name, list.sort.label(), marked);
    let table = Table::new(rows, fit_constraints(&fit, &layout))
        .header(header)
        .column_spacing(layout.spacing)
        .block(list.panel(&title));

    record_header_hits(hits, table_area, &fit, &layout, &cols, &targets);
    let drawn = draw_table(
        frame,
        table_area,
        table,
        &layout,
        TableRows {
            selected,
            count,
            viewport: Some(list.viewport),
        },
    );
    if let Some((rect, offset)) = drawn {
        push_group_hits(hits, rect, offset, &groups);
    }
    if let Some(chart_area) = chart_area {
        draw_chart_panel(
            frame,
            chart_area,
            app,
            chart.target,
            chart.chart,
            list.focus && split.chart_only(),
            hits,
        );
    }
    split.push_divider(app, area);
}

#[cfg(test)]
mod positions_tests {
    use super::positions_summary;
    use crate::tui::data::Position;

    fn position(token: u32, quantity: i64, pnl: f64, realised: f64, last_price: f64) -> Position {
        {
            let mut row = crate::tui::data::test_models::position();
            row.tradingsymbol = "TEST".into();
            row.exchange = "NSE".into();
            row.instrument_token = token;
            row.product = "MIS".into();
            row.overnight_quantity = 0;
            row.day_buy_quantity = 0;
            row.day_sell_quantity = 0;
            row.quantity = quantity;
            row.average_price = 40.0;
            row.last_price = last_price;
            row.close_price = 0.0;
            row.pnl = pnl;
            row.realised = realised;
            row.multiplier = 1.0;
            row
        }
    }

    #[test]
    fn positions_summary_splits_realized_and_unrealized() {
        let open = position(1, 10, 100.0, 0.0, 50.0);
        let squared = position(2, 0, 200.0, 200.0, 0.0);
        let summary = positions_summary(&[open, squared], |token| match token {
            1 => Some(55.0),
            _ => None,
        });
        assert_eq!(summary.total.to_bits(), 350.0_f64.to_bits());
        assert_eq!(summary.realized.to_bits(), 200.0_f64.to_bits());
        assert_eq!(summary.unrealized.to_bits(), 150.0_f64.to_bits());
        assert_eq!(summary.open, 1);
        assert_eq!(summary.total_count, 2);
    }

    #[test]
    fn an_open_position_without_an_average_price_stays_out_of_the_totals() {
        let priced = position(1, 10, 100.0, 0.0, 50.0);
        let mut unpriced = position(2, 10, 5_000.0, 40.0, 500.0);
        unpriced.average_price = 0.0;
        unpriced.m2m = 700.0;

        let summary = positions_summary(&[priced, unpriced], |_| None);

        assert_eq!(summary.total.to_bits(), 100.0_f64.to_bits());
        assert_eq!(summary.day.to_bits(), 0.0_f64.to_bits());
        assert_eq!(summary.realized.to_bits(), 0.0_f64.to_bits());
        assert_eq!(summary.unrealized.to_bits(), 100.0_f64.to_bits());
        assert_eq!(summary.open, 2);
    }

    #[test]
    fn day_pnl_moves_with_the_ltp_apart_from_total_pnl() {
        let mut carried = position(1, -10, 900.0, 0.0, 50.0);
        carried.m2m = -40.0;
        carried.multiplier = 2.0;
        let mut squared = position(2, 0, 801.0, 0.0, 50.0);
        squared.m2m = 276.0;
        squared.average_price = 0.0;

        let summary = positions_summary(&[carried, squared], |_| Some(53.0));

        assert_eq!(summary.total.to_bits(), (840.0_f64 + 801.0).to_bits());
        assert_eq!(summary.day.to_bits(), (-100.0_f64 + 276.0).to_bits());
    }
}
