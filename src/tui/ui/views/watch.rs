use super::book_state::state_body;
use super::groups::{GroupedRows, header_cell};
use super::table::{TableRows, draw_table, right, right_styled};
use crate::tui::app::App;
use crate::tui::format;
use crate::tui::marketwatch::{self, WatchItem};
use crate::tui::price_trail::{SAMPLES, Trail};
use crate::tui::ticks;
use crate::tui::ui;
use crate::tui::ui::chart::VBLOCKS;
use crate::tui::ui::columns::{
    self, FitCol, col, fit_constraints, fit_header, fit_row, table_budget,
};
use crate::tui::ui::pane::{PaneHits, WatchInput};
use crate::tui::workspace::PaneId;
use kiteconnect::ticker::Tick;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Row, Table};
use std::fmt::Write;

pub fn draw_watch_list(frame: &mut Frame, area: Rect, app: &App, pane: PaneId, focused: bool) {
    let input = WatchInput {
        rows: app.watch_rows_of(pane),
        watch: app.watch_view_of(pane),
        selected: app.pane_row(pane),
        viewport: app.watch_viewport_of(pane),
        focused,
    };
    draw_watch_pane(frame, area, app, &input, &PaneHits::new(&app.hit, pane));
}

fn watchlist_title(watch: marketwatch::Watch<'_, '_>) -> String {
    let mut title = format!("Watchlist · {}", watch.title());
    if watch.count() > 1 {
        write!(title, " ({}/{})", watch.position() + 1, watch.count())
            .expect("writing to a String");
    }
    // A pending change can be another list's.
    if watch.is_refreshing() {
        title.push_str(" · refreshing…");
    } else if let Some(pending) = watch.pending() {
        write!(title, " · {pending}…").expect("writing to a String");
    } else if watch.is_stale() {
        title.push_str(" · stale, r to reload");
    } else if watch.is_static() {
        title.push_str(" · read-only");
    }
    title
}

/// Why there are no rows to show, or `None` once the watchlist has loaded.
pub(in crate::tui::ui) fn watch_problem<'a>(
    watch: marketwatch::Watch<'a, '_>,
    rows: &[WatchItem],
) -> Option<WatchState<'a>> {
    use crate::tui::marketwatch::Unavailable;
    let loading = WatchState {
        tone: ui::MessageTone::Normal,
        headline: "Loading marketwatch...",
        detail: None,
        hint: None,
    };
    let failed = |err| WatchState {
        tone: ui::MessageTone::Error,
        headline: "Marketwatch unavailable",
        detail: Some(err),
        hint: Some("r Retry"),
    };
    let Some(unavailable) = watch.unavailable() else {
        if !rows.is_empty() {
            return None;
        }
        return if watch.detail().is_loading() || watch.is_refreshing() {
            Some(loading)
        } else {
            watch.error().map(failed)
        };
    };
    let state = match unavailable {
        Unavailable::NeedsLogin => WatchState {
            tone: ui::MessageTone::Error,
            headline: "Log in again to load your marketwatch",
            detail: Some("This session predates the marketwatch support."),
            hint: None,
        },
        Unavailable::Loading => loading,
        Unavailable::Failed => failed(watch.error().unwrap_or("no response")),
        Unavailable::Empty => WatchState {
            tone: ui::MessageTone::Normal,
            headline: "No watchlists",
            detail: None,
            hint: Some(": wl <name> Create a watchlist"),
        },
    };
    Some(state)
}

pub(in crate::tui::ui) struct WatchState<'a> {
    pub(in crate::tui::ui) tone: ui::MessageTone,
    pub(in crate::tui::ui) headline: &'static str,
    detail: Option<&'a str>,
    pub(in crate::tui::ui) hint: Option<&'static str>,
}

pub fn draw_watch_pane(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    input: &WatchInput<'_>,
    hits: &PaneHits<'_>,
) {
    if !input.rows.is_empty() && input.watch.unavailable().is_none() {
        draw_watch_table(frame, area, app, input, hits);
        return;
    }
    let title = if input.watch.unavailable().is_some() {
        "Watchlist".to_string()
    } else {
        watchlist_title(input.watch)
    };
    let state = watch_problem(input.watch, input.rows).unwrap_or(WatchState {
        tone: ui::MessageTone::Normal,
        headline: "Watchlist is empty",
        detail: None,
        hint: Some("/ Search and add instruments"),
    });
    state_body(
        frame,
        area,
        ui::focus_panel(title, input.focused),
        state.tone,
        state.headline,
        state.detail,
        state.hint,
    );
}

const WATCH_SYM_MIN: u16 = 12;
const WATCH_SYM_MAX: u16 = 24;
const WATCH_BELL_W: u16 = 3;
#[expect(
    clippy::cast_possible_truncation,
    reason = "the fixed sample count is far below u16::MAX"
)]
const WATCH_TREND_W: u16 = SAMPLES as u16;
const TREND_MIN_POINTS: usize = 4;
/// A trend spanning less than this share of the price is not stretched to the
/// full height, so a one-paisa flicker does not look like a real move.
const TREND_MIN_SPAN: f64 = 0.002;

pub(super) const WATCH_COLS: [FitCol; 8] = [
    col(WATCH_SYM_MIN, 0), // SYMBOL
    col(11, 2),            // LTP
    col(8, 1),             // CHG%
    col(10, 3),            // CHG
    col(10, 5),            // HIGH
    col(10, 6),            // LOW
    col(8, 4),             // VOL
    col(WATCH_TREND_W, 7), // TREND
];

pub(super) const WATCH_LABELS: [(&str, bool); 8] = [
    ("SYMBOL", false),
    ("LTP", true),
    ("CHG%", true),
    ("CHG", true),
    ("HIGH", true),
    ("LOW", true),
    ("VOL", true),
    ("TREND", false),
];

const WATCH_LTP: usize = 1;
const WATCH_CHG: usize = 3;
const WATCH_HIGH: usize = 4;
const WATCH_LOW: usize = 5;
const WATCH_TREND: usize = 7;

/// One bar per sample, scaled between the lowest and highest price shown. A
/// quiet trend stays around the middle bar.
/// `None` until there are enough samples to show a direction.
fn sparkline(trail: &Trail) -> Option<String> {
    let known = || trail.iter().copied().filter(|price| !price.is_nan());
    if known().count() < TREND_MIN_POINTS {
        return None;
    }
    let low = known().fold(f64::INFINITY, f64::min);
    let high = known().fold(f64::NEG_INFINITY, f64::max);
    let (base, span) = if high - low < low * TREND_MIN_SPAN {
        let span = low * TREND_MIN_SPAN;
        (f64::midpoint(low, high) - span * 3.0 / 7.0, span)
    } else {
        (low, high - low)
    };
    let mut bars = String::with_capacity(SAMPLES * VBLOCKS[0].len());
    for &price in trail {
        bars.push_str(if price.is_nan() {
            " "
        } else {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a price inside the span scales to 0..=7"
            )]
            let level = ((price - base) / span * 7.0).round() as usize;
            VBLOCKS[level]
        });
    }
    Some(bars)
}

fn trend_cell(app: &App, token: u32) -> Cell<'static> {
    app.price_trails
        .get(token)
        .and_then(sparkline)
        .map_or_else(Cell::default, |bars| {
            Cell::from(Span::styled(bars, format::dim()))
        })
}

fn watch_columns(rows: &[WatchItem], ticks: &[Option<&Tick>]) -> [FitCol; 8] {
    let cells = |text: fn(&Tick, &str) -> Option<String>| {
        rows.iter().zip(ticks).map(move |(item, tick)| {
            tick.and_then(|tick| text(tick, &item.exchange))
                .map_or(1, |text| text.len())
        })
    };
    let mut cols = WATCH_COLS;
    columns::floor_to_cells(
        &mut cols,
        WATCH_LTP,
        cells(|t, exchange| {
            t.last_price
                .map(|price| format::exchange_price(price, exchange))
        }),
    );
    columns::floor_to_cells(
        &mut cols,
        WATCH_CHG,
        cells(|t, exchange| {
            ticks::change(t).map(|change| format::signed_exchange_price(change, exchange))
        }),
    );
    columns::floor_to_cells(
        &mut cols,
        WATCH_HIGH,
        cells(|t, exchange| t.high.map(|price| format::exchange_price(price, exchange))),
    );
    columns::floor_to_cells(
        &mut cols,
        WATCH_LOW,
        cells(|t, exchange| t.low.map(|price| format::exchange_price(price, exchange))),
    );
    cols
}

/// The colour of a watchlist group on Kite Web. These are the nearest of the
/// 256 terminal colours, as some terminals cannot show RGB, lightened where
/// needed so that black text on them stays readable.
fn group_color(name: &str) -> Option<Color> {
    let index = match name {
        "COLOR_1" => 69,  // blue
        "COLOR_2" => 39,  // light blue
        "COLOR_3" => 133, // purple
        "COLOR_4" => 71,  // green
        "COLOR_5" => 208, // orange
        "COLOR_6" => 220, // yellow
        "COLOR_7" => 137, // brown
        "COLOR_8" => 203, // red
        _ => return None,
    };
    Some(Color::Indexed(index))
}

fn draw_watch_table(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    input: &WatchInput<'_>,
    hits: &PaneHits<'_>,
) {
    let labels: Vec<_> = input
        .rows
        .iter()
        .map(|item| (item.label(), app.alert_state(item.instrument_token)))
        .collect();
    let ticks: Vec<Option<&Tick>> = input
        .rows
        .iter()
        .map(|item| app.tick(item.instrument_token))
        .collect();
    let mut cols = watch_columns(input.rows, &ticks);
    let symbol_w = columns::widest(labels.iter().map(|(label, bell)| {
        format::display_width(label) + usize::from(bell.is_some()) * WATCH_BELL_W as usize
    }));
    let mut fit = columns::fit_columns(table_budget(area.width), 1, &cols);
    let whole_symbol_w = symbol_w.min(WATCH_SYM_MAX);
    if fit.shows(WATCH_TREND) && fit.flex(WATCH_SYM_MIN, WATCH_SYM_MAX) < whole_symbol_w {
        // The trend never costs a symbol its last characters.
        cols[WATCH_TREND].width = 0;
        fit = columns::fit_columns(table_budget(area.width), 1, &cols);
    }
    let layout = columns::spread(&fit, &cols, &[columns::text(0, symbol_w, WATCH_SYM_MAX)]);
    let sym_w = layout.width(0);

    let mut rows = GroupedRows::default();
    let mut first = 0;
    for members in input.rows.chunk_by(|a, b| a.group == b.group) {
        let header = input.watch.group_header(&members[0].group);
        let header = header.map(|(name, color)| {
            let columns = 0..WATCH_COLS.len();
            let (label, style) = match group_color(color) {
                Some(fill) => (
                    format!(" {name} "),
                    format::filled_style(fill).add_modifier(Modifier::BOLD),
                ),
                None => (name.to_string(), format::bold()),
            };
            Row::new([header_cell(
                "",
                &label,
                style,
                members.len(),
                columns,
                &fit,
                &layout,
            )])
        });
        let items = members.iter().enumerate().map(|(i, item)| {
            let (label, bell) = &labels[first + i];
            watch_row(app, item, ticks[first + i], &fit, || {
                watch_symbol_cell(label, *bell, sym_w)
            })
        });
        rows.push(header, true, items);
        first += members.len();
    }

    let selected = rows.cursor(input.selected, input.viewport);
    let count = rows.count();
    let table = Table::new(rows.take_rows(), fit_constraints(&fit, &layout))
        .header(fit_header(&fit, &WATCH_LABELS))
        .column_spacing(layout.spacing)
        .block(ui::focus_panel(watchlist_title(input.watch), input.focused));

    let drawn = draw_table(
        frame,
        area,
        table,
        &layout,
        TableRows {
            selected,
            count,
            viewport: Some(input.viewport),
        },
    );
    if let Some((rect, offset)) = drawn {
        rows.push_hits(hits, rect, offset);
    }
}

fn watch_row(
    app: &App,
    item: &WatchItem,
    tick: Option<&Tick>,
    fit: &columns::ColumnFit,
    symbol_cell: impl Fn() -> Cell<'static>,
) -> Row<'static> {
    let ltp = tick.and_then(|t| t.last_price);
    let change = tick.and_then(ticks::change);
    let change_pct = tick.and_then(ticks::change_percent);
    let change_style = change.map(format::change_style).unwrap_or_default();

    let ltp_style = match app.flash_dir(item.instrument_token) {
        Some(dir) if dir > 0 => Style::default()
            .fg(format::up())
            .add_modifier(Modifier::BOLD),
        Some(_) => Style::default()
            .fg(format::down())
            .add_modifier(Modifier::BOLD),
        None => change_style,
    };

    let fmt = |value: Option<f64>| {
        value.map_or_else(
            || ".".into(),
            |value| format::exchange_price(value, &item.exchange),
        )
    };
    fit_row(
        fit,
        &[
            &symbol_cell,
            &|| right_styled(fmt(ltp), ltp_style),
            &|| {
                right_styled(
                    change_pct.map_or_else(|| ".".into(), format::fit_percent),
                    change_style,
                )
            },
            &|| {
                right_styled(
                    change.map_or_else(
                        || ".".into(),
                        |change| format::signed_exchange_price(change, &item.exchange),
                    ),
                    change_style,
                )
            },
            &|| right(fmt(tick.and_then(|t| t.high))),
            &|| right(fmt(tick.and_then(|t| t.low))),
            &|| {
                right(
                    tick.and_then(|t| t.volume)
                        .map_or_else(|| ".".into(), format::compact_qty),
                )
            },
            &|| trend_cell(app, item.instrument_token),
        ],
    )
}

fn watch_symbol_cell(label: &str, bell: Option<bool>, sym_w: u16) -> Cell<'static> {
    let label_w = if bell.is_some() {
        sym_w.saturating_sub(WATCH_BELL_W)
    } else {
        sym_w
    };
    let mut symbol_spans = vec![Span::raw(format::pad_or_clip(label, label_w as usize))];
    if let Some(any_armed) = bell {
        let bell_style = if any_armed {
            Style::default().fg(format::warning())
        } else {
            format::dim()
        };
        symbol_spans.push(Span::styled(" 🔔", bell_style));
    }
    Cell::from(Line::from(symbol_spans))
}

#[cfg(test)]
mod watch_flash_render_tests {
    use super::super::draw_watch;
    use crate::tui::app::App;
    use crate::tui::event::AppEvent;
    use crate::tui::format;
    use crate::tui::marketwatch::WatchItem;
    use crate::tui::notes::Pad;
    use crate::tui::settings::Settings;
    use kiteconnect::KiteConnect;
    use kiteconnect::ticker::{Tick, TickerEvent};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::Modifier;
    use tokio::sync::mpsc;

    fn test_app() -> App {
        let client = KiteConnect::builder("test-key")
            .access_token(kiteconnect::AccessToken::new("tok").unwrap())
            .build()
            .expect("dummy client builds");
        let (events_tx, _events_rx) = mpsc::channel(8);
        App::new(
            client,
            events_tx,
            crate::tui::marketwatch::State::test_loaded(Vec::new()),
            Pad::default(),
            true,
            &Settings::default(),
        )
    }

    fn tick(price: f64) -> Tick {
        let mut tick = Tick::default();
        tick.instrument_token = 408_065;
        tick.last_price = Some(price);
        tick
    }

    fn rendered(app: &App) -> String {
        let mut terminal = Terminal::new(TestBackend::new(90, 8)).unwrap();
        terminal
            .draw(|frame| draw_watch(frame, frame.area(), app))
            .unwrap();
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect()
    }

    #[test]
    fn a_currency_row_keeps_four_decimals() {
        let mut app = test_app();
        app.set_watch_for_test(crate::tui::marketwatch::State::test_loaded(vec![
            WatchItem {
                tradingsymbol: "USDINR26SEPFUT".into(),
                exchange: "CDS".into(),
                instrument_token: 408_065,
                ..Default::default()
            },
        ]));
        let mut tick = tick(83.1225);
        tick.high = Some(83.1275);
        tick.low = Some(83.1075);
        tick.close = Some(83.1200);
        app.on_event(AppEvent::Ws(TickerEvent::Ticks(vec![tick])));
        let text = rendered(&app);
        for shown in ["83.1225", "+0.0025", "83.1275", "83.1075"] {
            assert!(text.contains(shown), "{shown}: {text}");
        }
    }

    #[test]
    fn the_trading_watch_leaf_follows_workspace_focus() {
        use crate::tui::workspace::{PaneId, Preset};
        for items in [
            Vec::new(),
            vec![WatchItem {
                tradingsymbol: "INFY".into(),
                exchange: "NSE".into(),
                instrument_token: 408_065,
                ..Default::default()
            }],
        ] {
            let mut app = test_app();
            app.set_watch_for_test(crate::tui::marketwatch::State::test_loaded(items));
            app.set_workspace(Preset::Trading);
            for (pane, marked) in [(PaneId::TradingOrders, false), (PaneId::TradingWatch, true)] {
                app.focus_pane_for_test(pane);
                for (w, h) in [(80, 24), (120, 35), (160, 45)] {
                    let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
                    terminal
                        .draw(|frame| crate::tui::ui::draw(frame, &app))
                        .unwrap();
                    let text: String = terminal
                        .backend()
                        .buffer()
                        .content()
                        .iter()
                        .map(ratatui::buffer::Cell::symbol)
                        .collect();
                    assert_eq!(
                        text.contains("> Watchlist"),
                        marked,
                        "{w}x{h} focus {pane:?}"
                    );
                    if w > 80 {
                        assert!(text.contains("Watchlist"), "{w}x{h}: the leaf is drawn");
                    }
                }
            }
        }
    }

    #[test]
    fn each_reason_there_are_no_rows_says_which_one_it_is() {
        use crate::tui::marketwatch::State;

        let mut app = test_app();

        app.set_watch_for_test(State::remote(None, String::new(), None));
        let text = rendered(&app);
        assert!(
            text.contains("Log in again to load your marketwatch"),
            "{text}"
        );
        assert!(
            text.contains("This session predates the marketwatch support."),
            "{text}"
        );

        app.set_watch_for_test(State::remote(None, String::new(), None));
        app.watch.test_set_reachable();
        assert!(rendered(&app).contains("Loading marketwatch..."));

        app.watch.set_catalog(Err("offline".to_string()));
        let text = rendered(&app);
        assert!(text.contains("Marketwatch unavailable"), "{text}");
        assert!(text.contains("offline"), "{text}");
        assert!(text.contains("r Retry"), "{text}");

        app.watch
            .set_catalog(Ok(crate::tui::marketwatch::Catalog::default()));
        let text = rendered(&app);
        assert!(text.contains("No watchlists"), "{text}");
        assert!(text.contains(": wl <name> Create a watchlist"), "{text}");

        app.set_watch_for_test(State::test_loaded(Vec::new()));
        let text = rendered(&app);
        assert!(text.contains("Watchlist is empty"), "{text}");
        assert!(text.contains("/ Search and add instruments"), "{text}");
    }

    #[test]
    fn a_failed_read_reads_as_a_failure_and_an_empty_list_does_not() {
        use crate::tui::marketwatch::State;
        let _guard = crate::tui::settings::theme_guard(crate::tui::settings::Theme::DEFAULT);

        let headline_fg = |app: &App, needle: &str| {
            let mut terminal = Terminal::new(TestBackend::new(90, 8)).unwrap();
            terminal
                .draw(|frame| draw_watch(frame, frame.area(), app))
                .unwrap();
            let buffer = terminal.backend().buffer().clone();
            let first = needle.chars().next().expect("a needle");
            for y in 0..8 {
                for x in 0..90u16 {
                    if buffer[(x, y)].symbol() == first.to_string() {
                        let row: String = (x..90).map(|c| buffer[(c, y)].symbol()).collect();
                        if row.starts_with(needle) {
                            return buffer[(x, y)].fg;
                        }
                    }
                }
            }
            panic!("{needle:?} is not on screen");
        };

        let mut app = test_app();
        app.set_watch_for_test(State::remote(None, String::new(), None));
        app.watch.test_set_reachable();
        app.watch.set_catalog(Err("offline".to_string()));
        assert_eq!(
            headline_fg(&app, "Marketwatch unavailable"),
            format::error()
        );

        app.set_watch_for_test(State::test_loaded(Vec::new()));
        assert_ne!(
            headline_fg(&app, "Watchlist is empty"),
            format::error(),
            "an empty list is a state, not a failure"
        );
    }

    #[test]
    fn the_title_names_the_open_list_and_what_it_is_doing() {
        let mut app = test_app();
        app.watch.test_push(WatchItem {
            exchange: "NSE".into(),
            tradingsymbol: "INFY".into(),
            instrument_token: 408_065,
            segment: "NSE".into(),
            ..WatchItem::default()
        });
        let text = rendered(&app);
        assert!(text.contains("Watchlist"), "{text}");
        assert!(text.contains("default"), "{text}");

        app.watch.test_set_static();
        assert!(rendered(&app).contains("read-only"));
    }

    #[test]
    fn a_live_ltp_flash_keeps_the_selected_row_highlight_intact() {
        let _guard = crate::tui::settings::theme_guard(crate::tui::settings::Theme::DEFAULT);
        let mut app = test_app();
        app.watch.test_push(WatchItem {
            exchange: "NSE".into(),
            tradingsymbol: "INFY".into(),
            instrument_token: 408_065,
            segment: "NSE".into(),
            ..WatchItem::default()
        });
        app.on_event(AppEvent::Ws(TickerEvent::Ticks(vec![tick(99.0)])));
        app.on_event(AppEvent::Ws(TickerEvent::Ticks(vec![tick(100.0)])));

        let width = 90;
        let mut terminal = Terminal::new(TestBackend::new(width, 8)).unwrap();
        terminal
            .draw(|frame| draw_watch(frame, frame.area(), &app))
            .unwrap();
        let buffer = terminal.backend().buffer().clone();
        let row = 2;
        let ltp_start = (0..width.saturating_sub(5))
            .find(|&x| {
                ["1", "0", "0", ".", "0", "0"]
                    .iter()
                    .enumerate()
                    .all(|(offset, symbol)| {
                        buffer[(x + u16::try_from(offset).unwrap(), row)].symbol() == *symbol
                    })
            })
            .expect("rendered LTP");
        let cell = &buffer[(ltp_start, row)];
        assert_eq!(cell.fg, format::up());
        assert!(cell.modifier.contains(Modifier::BOLD));
        assert_ne!(cell.bg, format::up());
        assert_ne!(cell.bg, format::down());
    }

    fn mrf_rows(width: u16) -> Vec<String> {
        let mut app = test_app();
        app.watch.test_push(WatchItem {
            exchange: "NSE".into(),
            tradingsymbol: "MRF".into(),
            instrument_token: 582_913,
            segment: "NSE".into(),
            ..WatchItem::default()
        });
        let mut tick = Tick::default();
        tick.instrument_token = 582_913;
        tick.last_price = Some(126_040.0);
        tick.close = Some(125_105.0);
        tick.high = Some(126_475.0);
        tick.low = Some(123_760.0);
        app.on_event(AppEvent::Ws(TickerEvent::Ticks(vec![tick])));
        let mut terminal = Terminal::new(TestBackend::new(width, 4)).unwrap();
        terminal
            .draw(|frame| draw_watch(frame, frame.area(), &app))
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..4)
            .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
            .collect()
    }

    /// The header and row of a one-row list after one LTP every 30 seconds.
    fn trend_rows(width: u16, symbol: &str, prices: &[f64]) -> Vec<String> {
        let mut app = test_app();
        app.watch.test_push(WatchItem {
            exchange: "NSE".into(),
            tradingsymbol: symbol.into(),
            instrument_token: 408_065,
            segment: "NSE".into(),
            ..WatchItem::default()
        });
        for (epoch, price) in (0..).step_by(30).zip(prices) {
            app.on_event(AppEvent::Ws(TickerEvent::Ticks(vec![tick(*price)])));
            app.price_trails.sample(epoch, &app.ticks, |_| true);
        }
        let mut terminal = Terminal::new(TestBackend::new(width, 4)).unwrap();
        terminal
            .draw(|frame| draw_watch(frame, frame.area(), &app))
            .unwrap();
        let buffer = terminal.backend().buffer();
        (1..3)
            .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
            .collect()
    }

    fn bars(row: &str) -> String {
        row.chars()
            .filter(|glyph| ('▁'..='█').contains(glyph))
            .collect()
    }

    #[test]
    fn the_trend_is_blank_until_four_samples_are_in() {
        for prices in [&[][..], &[100.0], &[100.0, 101.0, 102.0]] {
            let rows = trend_rows(120, "INFY", prices);
            assert!(rows[0].contains("TREND"), "{rows:?}");
            assert_eq!(bars(&rows[1]), "", "{prices:?}");
        }
        let rows = trend_rows(120, "INFY", &[100.0, 107.0, 103.0, 100.0]);
        assert!(
            rows[1].contains("      ▁█▄▁"),
            "newest on the right: {rows:?}"
        );
    }

    #[test]
    fn a_full_trend_draws_the_last_ten_samples_to_their_own_scale() {
        let prices: Vec<f64> = [500.0, 900.0]
            .into_iter()
            .chain([
                100.0, 101.0, 102.0, 103.0, 104.0, 105.0, 106.0, 107.0, 100.0, 107.0,
            ])
            .collect();
        let rows = trend_rows(120, "INFY", &prices);
        assert_eq!(bars(&rows[1]), "▁▂▃▄▅▆▇█▁█");

        let rows = trend_rows(120, "INFY", &[250.0; 10]);
        assert_eq!(bars(&rows[1]), "▄▄▄▄▄▄▄▄▄▄", "an unchanged price is level");
    }

    #[test]
    fn a_flicker_of_one_paisa_is_drawn_level_and_a_real_move_is_not() {
        let trend = |prices: &[f64]| bars(&trend_rows(120, "INFY", prices)[1]);
        assert_eq!(trend(&[100.0, 100.01, 100.0, 100.01]), "▄▄▄▄");
        assert_eq!(trend(&[100.0, 100.1, 100.0, 100.1]), "▂▆▂▆");
        assert_eq!(trend(&[100.0, 103.0, 100.0, 103.0]), "▁█▁█");
    }

    #[test]
    fn the_trend_is_the_first_column_a_narrow_pane_hides() {
        let prices = [100.0, 101.0, 102.0, 103.0, 104.0];
        for (width, shown) in [(60, false), (80, false), (89, false), (90, true)] {
            let rows = trend_rows(width, "INFY", &prices);
            assert_eq!(rows[0].contains("TREND"), shown, "{width}: {rows:?}");
            assert_eq!(!bars(&rows[1]).is_empty(), shown, "{width}: {rows:?}");
        }
        let rows = trend_rows(89, "INFY", &prices);
        assert!(
            rows[0].contains("LOW") && rows[0].contains("VOL"),
            "{rows:?}"
        );

        let long = "NIFTY25DEC26000CE";
        let rows = trend_rows(90, long, &prices);
        assert!(!rows[0].contains("TREND"), "{rows:?}");
        assert!(rows[1].contains("NSE:NIFTY25DEC26000CE"), "{rows:?}");
    }

    #[test]
    fn a_six_digit_price_draws_whole_in_every_price_column() {
        let rows = mrf_rows(120);
        for value in ["1,26,040.00", "+935.00", "1,26,475.00", "1,23,760.00"] {
            assert!(rows[2].contains(value), "{value} missing: {:?}", rows[2]);
        }
    }

    #[test]
    fn a_six_digit_price_is_whole_or_absent_at_every_width() {
        let whole = ["1,26,040.00", "1,26,475.00", "1,23,760.00"];
        for width in 30..=120u16 {
            let row = &mrf_rows(width)[2];
            for token in row.split_whitespace() {
                if token.contains(',') && !token.starts_with('+') {
                    assert!(
                        whole.contains(&token),
                        "width {width} drew a partial price {token:?}: {row:?}"
                    );
                }
            }
        }
    }
}
