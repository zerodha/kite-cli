use super::bids::fit_amount;
use super::book_state::{BookState, book_state, state_body};
use super::headers::{mf_header_sort, mf_sort_targets};
use super::table::{
    TableRows, record_header_hits, right, right_styled, selectable_table, sorted_title,
    totals_strip,
};
use crate::tui::app::{App, MfSort};
use crate::tui::data::{MfHolding, fund_display_name, mf_totals};

use crate::tui::format;
use crate::tui::ui;
use crate::tui::ui::columns::{self, FitCol, col, fit_constraints, fit_row, table_budget};
use crate::tui::ui::pane::{BookList, PaneHits};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::widgets::{Cell, Row, Table};

fn pct_or_dash(pct: Option<f64>) -> (String, Style) {
    match pct {
        Some(v) => (format::percent_within(v, MF_PCT_W), format::change_style(v)),
        None => (".".into(), Style::default()),
    }
}

const MF_NAME_MIN: u16 = 14;
const MF_NAME_MAX: u16 = 48;
const MF_AMOUNT_W: u16 = 13;
const MF_PNL_W: u16 = 12;
const MF_PCT_W: u16 = 9;
const MF_QTY: usize = 1;
const MF_AVG: usize = 2;
const MF_NAV: usize = 3;
/// QTY, AVG, INVESTED, CUR.VAL, P&L and RET%.
const MF_ACCOUNT: [usize; 6] = [1, 2, 4, 5, 6, 7];

pub(super) const MF_COLS: [FitCol; 9] = [
    col(MF_NAME_MIN, 0), // FUND
    col(12, 6),          // QTY
    col(10, 8),          // AVG
    col(10, 5),          // NAV
    col(MF_AMOUNT_W, 4), // INVESTED
    col(MF_AMOUNT_W, 2), // CUR.VAL
    col(MF_PNL_W, 1),    // P&L
    col(MF_PCT_W, 3),    // RET%
    col(MF_PCT_W, 7),    // DAY%
];

pub(super) const MF_LABELS: [(&str, bool); 9] = [
    ("FUND", false),
    ("QTY", true),
    ("AVG", true),
    ("NAV", true),
    ("INVESTED", true),
    ("CUR.VAL", true),
    ("P&L", true),
    ("RET%", true),
    ("DAY%", true),
];

fn units(value: f64) -> String {
    format!("{value:.3}")
}

fn mf_columns(mf: &[MfHolding], privacy: bool, sortable: &[usize]) -> Vec<FitCol> {
    let mut cols = columns::sort_floors(&MF_COLS, &MF_LABELS, sortable);
    columns::mask_account(&mut cols, privacy, &MF_ACCOUNT);
    for (idx, value) in [
        (MF_QTY, (|h| h.quantity) as fn(&MfHolding) -> f64),
        (MF_AVG, |h| h.average_price),
        (MF_NAV, |h| h.last_price),
    ] {
        columns::floor_to_cells(&mut cols, idx, mf.iter().map(|h| units(value(h)).len()));
    }
    cols
}

fn mf_row(h: &MfHolding, fit: &columns::ColumnFit, name_w: u16) -> Row<'static> {
    let amount = |value: f64| {
        right(fit_amount(
            value,
            format::price(value),
            MF_AMOUNT_W as usize,
        ))
    };
    fit_row(
        fit,
        &[
            &|| {
                Cell::from(format::pad_or_clip(
                    fund_display_name(&h.tradingsymbol),
                    name_w as usize,
                ))
            },
            &|| right(units(h.quantity)),
            &|| right(units(h.average_price)),
            &|| right(units(h.last_price)),
            &|| amount(crate::tui::data::mf_invested(h)),
            &|| amount(crate::tui::data::mf_current(h)),
            &|| {
                let pnl = crate::tui::data::mf_pnl(h);
                right_styled(
                    format::fit_money(pnl, &format::signed_price(pnl), MF_PNL_W as usize),
                    format::change_style(pnl),
                )
            },
            &|| {
                let (text, style) = pct_or_dash(crate::tui::data::mf_return_pct(h));
                right_styled(text, style)
            },
            &|| {
                let (text, style) = pct_or_dash(crate::tui::data::mf_day_change_pct(h));
                right_styled(text, style)
            },
        ],
    )
}

pub fn draw_mf_pane(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    list: &BookList<'_, MfSort>,
    hits: &PaneHits<'_>,
) {
    let Some(mf) = &app.mf_holdings else {
        book_state(frame, area, "MF", BookState::Unknown, list.focus);
        return;
    };
    if mf.is_empty() {
        state_body(
            frame,
            area,
            list.panel("MF"),
            ui::MessageTone::Normal,
            "No mutual fund holdings",
            None,
            Some("Invest in direct MFs at coin.zerodha.com"),
        );
        return;
    }

    let targets = mf_sort_targets();
    let cols = mf_columns(mf, app.privacy, &targets.map(|(idx, _)| idx));
    let fit = columns::fit_columns(table_budget(area.width), 1, &cols);
    let layout = columns::spread(
        &fit,
        &cols,
        &[columns::text(
            0,
            columns::widest(
                mf.iter()
                    .map(|h| format::display_width(fund_display_name(&h.tradingsymbol))),
            ),
            MF_NAME_MAX,
        )],
    );
    let name_w = layout.width(0);
    let display = list.display;
    let rows: Vec<Row> = display
        .iter()
        .map(|&i| mf_row(&mf[i], &fit, name_w))
        .collect();

    let (header, marked) =
        columns::fit_header_sorted(&fit, &layout, &MF_LABELS, mf_header_sort(list.sort));
    let title = sorted_title("MF", list.sort.label(), marked);
    let strip = (!app.privacy)
        .then(|| totals_strip(area.width, &list.title(&title), &mf_totals(mf)))
        .flatten();
    let mut block = list.panel(&title);
    if let Some(strip) = strip {
        block = block.title(strip);
    }
    let table = Table::new(rows, fit_constraints(&fit, &layout))
        .header(header)
        .column_spacing(layout.spacing)
        .block(block);

    record_header_hits(hits, area, &fit, &layout, &cols, &targets);
    selectable_table(
        frame,
        area,
        table,
        &layout,
        TableRows {
            selected: list.selected,
            count: mf.len(),
            viewport: Some(list.viewport),
        },
        hits,
    );
}
