use crate::tui::ticks;
use std::collections::HashSet;

use crate::tui::app::App;
use crate::tui::form::FormViewport;
use crate::tui::format;
use crate::tui::ui;
use crate::tui::ui::columns::{self, FitCol, col};
use crate::tui::ui::views::watch_problem;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

const IDX_SYM_MIN: u16 = 6;
const IDX_SYM_MAX: u16 = 12;

const IDX_COLS: [FitCol; 4] = [
    col(IDX_SYM_MIN, 0), // SYMBOL
    col(11, 1),          // LEVEL
    col(11, 3),          // CHG (2 spaces + 9)
    col(10, 2),          // CHG% (" (" + 7 + ")")
];

pub(in crate::tui::ui) fn index_lines(app: &App, width: u16) -> Vec<Line<'static>> {
    let mut seen: HashSet<u32> = HashSet::new();
    let mut indices: Vec<(&str, u32)> = Vec::new();
    for item in app.watch_items() {
        if item.is_index() && seen.insert(item.instrument_token) {
            indices.push((item.tradingsymbol.as_str(), item.instrument_token));
        }
    }
    indices.sort_by(|a, b| a.0.cmp(b.0));

    let fit = columns::fit_columns(width.saturating_sub(1), 0, &IDX_COLS);
    let symbol_w = fit.flex(IDX_SYM_MIN, IDX_SYM_MAX) as usize;

    let mut lines: Vec<Line> = Vec::new();
    for (symbol, token) in &indices {
        let Some(tick) = app.tick(*token) else {
            continue;
        };
        let Some(level) = tick.last_price else {
            continue;
        };
        let change = ticks::change(tick);
        let pct = ticks::change_percent(tick);
        let style = change.map(format::change_style).unwrap_or_default();
        let mut spans = vec![Span::raw(format!(
            " {}",
            format::pad_or_clip(symbol, symbol_w)
        ))];
        if fit.shows(1) {
            spans.push(Span::styled(
                format!("{:>11}", format::price(level)),
                format::bold(),
            ));
        }
        if let (Some(change), Some(pct)) = (change, pct) {
            if fit.shows(2) {
                let change_text = format::fit_money(change, &format::signed_price(change), 9);
                spans.push(Span::styled(format!("  {change_text:>9}"), style));
            }
            if fit.shows(3) {
                spans.push(Span::styled(
                    format!(" ({:>7})", format::percent(pct)),
                    style,
                ));
            }
        }
        lines.push(Line::from(spans));
    }

    if lines.is_empty() {
        lines = empty_lines(app, indices.is_empty(), width);
    }
    lines
}

/// The rows come from the Trading watchlist, so this says what keeps an index
/// from showing there, and how to add one from here.
fn empty_lines(app: &App, no_index: bool, width: u16) -> Vec<Line<'static>> {
    let (style, headline, hint) = if !no_index {
        (format::dim(), "waiting for index quotes…", None)
    } else if let Some(problem) = watch_problem(app.watch_view(), app.watch_items()) {
        let style = match problem.tone {
            ui::MessageTone::Normal => format::dim(),
            ui::MessageTone::Error => Style::default().fg(format::error()),
        };
        (style, problem.headline, problem.hint)
    } else {
        (
            format::dim(),
            "No index in this watchlist",
            Some("Ctrl-K, type a name, Enter to add"),
        )
    };
    let text_width = usize::from(width.saturating_sub(1));
    let row = |text: &str, style| {
        ui::text::wrap_prose(text, text_width)
            .into_iter()
            .map(move |row| Line::from(Span::styled(format!(" {row}"), style)))
    };
    row(headline, style)
        .chain(hint.into_iter().flat_map(|hint| row(hint, format::dim())))
        .collect()
}

pub(in crate::tui::ui) fn render_index_panel(
    frame: &mut Frame,
    area: Rect,
    lines: Vec<Line<'static>>,
    view: &FormViewport,
    focused: bool,
) {
    let block = ui::focus_panel("Indices", focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    ui::text::draw_scrolled(frame, inner, lines, view);
}

#[cfg(test)]
mod tests {
    use crate::tui::ui::dashboard::fixtures::test_app;

    #[test]
    fn index_lines_drop_columns_instead_of_clipping() {
        use crate::tui::marketwatch::WatchItem;
        use kiteconnect::ticker::Tick;

        let mut app = test_app();
        app.set_watch_for_test(crate::tui::marketwatch::State::test_loaded(vec![
            WatchItem {
                exchange: "NSE".into(),
                tradingsymbol: "NIFTY BANK".into(),
                instrument_token: 260_105,
                segment: "INDICES".into(),
                ..WatchItem::default()
            },
        ]));
        app.ticks.insert(260_105, {
            let mut value = Tick::default();
            value.instrument_token = 260_105;
            value.last_price = Some(56_789.45);
            value.close = Some(56_666.40);
            value.is_index = true;
            value
        });
        for width in 10..=80u16 {
            let text: String = super::index_lines(&app, width)
                .iter()
                .flat_map(|line| line.spans.iter())
                .map(|span| span.content.as_ref().to_string())
                .collect();
            assert!(
                text.chars().count() <= width as usize,
                "width {width} overflows: {text:?}"
            );
            for (full, tail) in [("56,789.45", "789.45"), ("+123.05", "23.05")] {
                assert!(
                    text.contains(full) || !text.contains(tail),
                    "width {width}: partial {full}: {text:?}"
                );
            }
        }
    }

    fn text(app: &crate::tui::app::App, width: u16) -> Vec<String> {
        super::index_lines(app, width)
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn a_watchlist_without_an_index_says_how_to_add_one_from_the_overview() {
        use crate::tui::marketwatch::{State, WatchItem};
        let mut app = test_app();
        let hint = [
            " No index in this watchlist",
            " Ctrl-K, type a name, Enter to add",
        ];
        assert_eq!(text(&app, 40), hint, "an empty watchlist");
        app.set_watch_for_test(State::test_loaded(vec![WatchItem {
            exchange: "NSE".into(),
            tradingsymbol: "INFY".into(),
            instrument_token: 408_065,
            segment: "NSE".into(),
            ..WatchItem::default()
        }]));
        assert_eq!(text(&app, 40), hint, "a watchlist of stocks");
        for width in 10..=40u16 {
            assert!(
                text(&app, width)
                    .iter()
                    .all(|row| row.chars().count() <= usize::from(width)),
                "width {width}: {:?}",
                text(&app, width)
            );
        }
    }

    #[test]
    fn a_watchlist_that_did_not_load_is_not_one_without_an_index() {
        use crate::tui::marketwatch::State;
        let mut app = test_app();
        let mut watch = State::remote(None, String::new(), None);
        watch.test_set_reachable();
        app.set_watch_for_test(watch);
        assert_eq!(text(&app, 40), [" Loading marketwatch..."]);

        app.watch.set_catalog(Err("offline".to_string()));
        assert_eq!(text(&app, 40), [" Marketwatch unavailable", " r Retry"]);

        app.watch
            .set_catalog(Ok(crate::tui::marketwatch::Catalog::default()));
        assert_eq!(
            text(&app, 40),
            [" No watchlists", " : wl <name> Create a watchlist"]
        );
    }
}
