use super::layout::{draw_scrolled_body, modal_block, text_area};
use crate::tui::app::App;
use crate::tui::form::FormViewport;
use crate::tui::format;
use ratatui::Frame;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

const FUNDS_LABEL_W: u16 = 20;
const FUNDS_VAL_W: u16 = 16;

#[expect(
    clippy::too_many_lines,
    reason = "declarative fund rows keep segment display order together"
)]
pub(super) fn funds_lines(app: &App) -> Vec<Line<'static>> {
    use crate::tui::data::FundsSegment;

    let label_width = usize::from(FUNDS_LABEL_W);
    let value_width = usize::from(FUNDS_VAL_W);

    let header_row = |left: &str, equity: &str, commodity: &str, style: Style| {
        Line::from(vec![
            Span::styled(format!("{left:<label_width$}"), style),
            Span::styled(format!("{equity:>value_width$}"), style),
            Span::styled("  ", style),
            Span::styled(format!("{commodity:>value_width$}"), style),
        ])
    };

    // A dash is a figure Kite did not send, or one that has not loaded.
    let amount = |value: Option<f64>, style: Style| {
        let Some(value) = value else {
            return Span::styled(format!("{:>value_width$}", "–"), format::dim());
        };
        if app.privacy {
            Span::styled(format!("{:>value_width$}", format::MASK), format::dim())
        } else {
            Span::styled(format!("{:>value_width$}", format::inr(value)), style)
        }
    };

    let eq = app.funds.as_ref().map(|funds| &funds.equity);
    let co = app
        .funds
        .as_ref()
        .and_then(|funds| funds.commodity.as_ref());
    let money_row = |label: &str, read: fn(&FundsSegment) -> Option<f64>| {
        let cell = |segment: Option<&FundsSegment>| {
            let value = segment.and_then(read);
            let style = if value == Some(0.0) {
                format::dim()
            } else {
                Style::default()
            };
            amount(value, style)
        };
        Line::from(vec![
            Span::styled(format!("{label:<label_width$}"), format::dim()),
            cell(eq),
            Span::raw("  "),
            cell(co),
        ])
    };

    let mut lines: Vec<Line> = Vec::new();

    if app.funds.is_none() {
        lines.push(if app.funds_failed {
            Line::from(Span::styled(
                "funds did not load",
                Style::default().fg(format::warning()),
            ))
        } else {
            Line::from(Span::styled("loading funds…", format::dim()))
        });
    }

    lines.push(header_row(
        "",
        "Equity",
        "Commodity",
        format::bold().add_modifier(Modifier::BOLD),
    ));
    lines.push(Line::default());

    lines.push(Line::from(Span::styled("Available", format::title_style())));
    lines.push(money_row("Cash", |segment| Some(segment.available.cash)));
    lines.push(money_row("Opening balance", |segment| {
        Some(segment.available.opening_balance)
    }));
    lines.push(money_row("Collateral", |segment| {
        Some(segment.available.collateral)
    }));
    lines.push(money_row("Intraday payin", |segment| {
        Some(segment.available.intraday_payin)
    }));
    lines.push(money_row("Live balance", |segment| {
        segment.available.live_balance
    }));

    lines.push(Line::default());
    lines.push(Line::from(Span::styled("Utilised", format::title_style())));
    lines.push(money_row("Debits", |segment| Some(segment.utilised.debits)));
    lines.push(money_row("Collateral (Liquid)", |segment| {
        Some(segment.utilised.liquid_collateral)
    }));
    lines.push(money_row("Collateral (Equity)", |segment| {
        Some(segment.utilised.stock_collateral)
    }));
    lines.push(money_row("SPAN", |segment| Some(segment.utilised.span)));
    lines.push(money_row("Exposure", |segment| {
        Some(segment.utilised.exposure)
    }));
    lines.push(money_row("Option premium", |segment| {
        Some(segment.utilised.option_premium)
    }));
    lines.push(money_row("M2M realised", |segment| {
        Some(segment.utilised.m2m_realised)
    }));
    lines.push(money_row("M2M unrealised", |segment| {
        Some(segment.utilised.m2m_unrealised)
    }));
    lines.push(money_row("Delivery", |segment| {
        Some(segment.utilised.delivery)
    }));
    lines.push(money_row("Payout", |segment| Some(segment.utilised.payout)));

    lines.push(Line::default());
    let net_cell = |segment: Option<&FundsSegment>| {
        let value = segment.map(|segment| segment.net);
        let style = if value == Some(0.0) {
            format::dim()
        } else {
            format::bold()
        };
        amount(value, style)
    };
    lines.push(Line::from(vec![
        Span::styled(format!("{:<label_width$}", "Net"), format::bold()),
        net_cell(eq),
        Span::raw("  "),
        net_cell(co),
    ]));

    lines
}

/// The title says when the figures are old, as rows can scroll out of view.
pub(super) fn funds_title(app: &App) -> String {
    match (&app.funds, app.funds_failed, app.funds_read_at) {
        (Some(_), true, Some(at)) => {
            // Short, as the badge for hidden panes covers the end of a pane's title.
            format!("Funds | old, {}", format::clock_ist(at))
        }
        _ => "Funds".to_string(),
    }
}

pub(super) fn draw_funds(frame: &mut Frame, view: &FormViewport, app: &App) {
    let mut lines = funds_lines(app);
    // Without its blank lines the window fits a terminal of 24 rows.
    if usize::from(frame.area().height) < lines.len() + 4 {
        lines.retain(|line| line.width() > 0);
    }
    let box_width: u16 = FUNDS_LABEL_W + FUNDS_VAL_W + 2 + FUNDS_VAL_W + 2;
    let area = text_area(frame.area(), box_width, lines.len());
    let inner = modal_block(
        frame,
        app,
        area,
        format!(" {} ", funds_title(app)),
        Style::default().fg(format::accent()),
    );
    draw_scrolled_body(frame, app, inner, lines, view);
}

#[cfg(test)]
mod render_tests {
    use super::super::render_tests::{rendered_text, test_app};
    use super::{App, draw_funds};
    use crate::tui::data::DataEvent;
    use crate::tui::event::AppEvent;
    use crate::tui::form::FormViewport;
    use crate::tui::workspace::{PaneId, Preset};

    #[test]
    fn funds_modal_renders_liquid_and_equity_collateral_components() {
        let mut app = test_app();
        let mut funds = crate::tui::data::test_models::funds();
        funds.equity.utilised.liquid_collateral = 123.0;
        funds.equity.utilised.stock_collateral = 679.0;
        app.funds = Some(funds);

        let text = rendered_text(100, 30, |frame| {
            draw_funds(frame, &FormViewport::default(), &app);
        });
        assert!(text.contains("Collateral (Liquid)"), "{text}");
        assert!(text.contains("Collateral (Equity)"), "{text}");
        assert!(text.contains("₹123"), "{text}");
        assert!(text.contains("₹679"), "{text}");
    }

    #[test]
    fn a_figure_kite_did_not_send_is_a_dash_and_not_zero() {
        let row = |app: &App, label: &str| {
            let text = rendered_text(100, 30, |frame| {
                draw_funds(frame, &FormViewport::default(), app);
            });
            text.lines()
                .find(|line| line.contains(label))
                .unwrap_or_else(|| panic!("{label}: {text}"))
                .to_string()
        };
        let count = |line: &str, text: &str| line.matches(text).count();

        let mut app = test_app();
        assert_eq!(count(&row(&app, "Cash"), "–"), 2, "nothing has loaded");

        let mut funds = crate::tui::data::test_models::funds();
        funds.equity.available.live_balance = None;
        funds.equity.available.cash = 0.0;
        funds.commodity = None;
        app.on_event(AppEvent::Data(DataEvent::Margins(Ok(Box::new(funds)))));
        let cash = row(&app, "Cash");
        assert_eq!((count(&cash, "₹0"), count(&cash, "–")), (1, 1), "{cash}");
        assert_eq!(count(&row(&app, "Live balance"), "–"), 2);
        assert_eq!(count(&row(&app, "Net"), "–"), 1);
    }

    #[test]
    fn a_failed_refresh_says_how_old_the_funds_are() {
        let mut app = test_app();
        let text = |app: &App| {
            rendered_text(100, 24, |frame| {
                draw_funds(frame, &FormViewport::default(), app);
            })
        };
        let failed = || AppEvent::Data(DataEvent::Margins(Err("timed out".into())));
        assert!(text(&app).contains("loading funds"));
        app.on_event(failed());
        assert!(text(&app).contains("funds did not load"));

        let funds = || {
            let funds = crate::tui::data::test_models::funds();
            AppEvent::Data(DataEvent::Margins(Ok(Box::new(funds))))
        };
        app.on_event(funds());
        assert!(!text(&app).contains("funds did not load"));
        app.funds_read_at = Some(1_798_000_000);
        app.on_event(failed());
        let shown = text(&app);
        let time = crate::tui::format::clock_ist(1_798_000_000);
        assert!(shown.contains(&format!("Funds | old, {time}")), "{shown}");
        for line in ["Net", "Equity", "Payout"] {
            assert!(shown.contains(line), "24 rows show it all: {shown}");
        }
        app.funds_view.scroll_to_end();
        app.set_workspace(Preset::Portfolio);
        app.focus_pane_for_test(PaneId::PortfolioFunds);
        for (width, height) in [(40, 20), (44, 30), (160, 50)] {
            let screen = rendered_text(width, height, |frame| crate::tui::ui::draw(frame, &app));
            assert!(screen.contains(&time), "{width}: {screen}");
        }
        app.on_event(funds());
        assert!(!text(&app).contains("| old"));
    }
}
