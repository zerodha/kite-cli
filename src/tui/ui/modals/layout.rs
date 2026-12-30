use crate::tui::app::App;
use crate::tui::form::FormViewport;
use crate::tui::format;
use crate::tui::ui::forms::wrap_cells;
use crate::tui::ui::{HitAction, HitList, HitText, centered};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, ListState, Paragraph};

pub(in crate::tui::ui) fn modal_block(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    title: impl Into<Line<'static>>,
    border: Style,
) -> Rect {
    app.hit.borrow_mut().push(area, HitAction::Capture);
    frame.render_widget(Clear, area);
    let block = Block::bordered()
        .title(title.into())
        .style(crate::tui::ui::bar_style())
        .border_style(border);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    inner
}

/// Where a modal with `rows` of text goes. It leaves the header and the hints free.
pub(super) fn text_area(frame: Rect, width: u16, rows: usize) -> Rect {
    let height = u16::try_from(rows)
        .unwrap_or(u16::MAX)
        .saturating_add(2)
        .min(frame.height.saturating_sub(2));
    centered(frame, width, height)
}

/// Draws the text of a modal that has no fields, so keys and the wheel scroll it.
pub(super) fn draw_scrolled_body(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    lines: Vec<Line<'static>>,
    view: &FormViewport,
) {
    app.hit
        .borrow_mut()
        .push(area, HitAction::Text(HitText::ModalBody));
    crate::tui::ui::text::draw_scrolled(frame, area, lines, view);
}

pub(super) fn record_list_hits(app: &App, area: Rect, state: &ListState, list: HitList) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    app.hit.borrow_mut().push(
        area,
        HitAction::Rows {
            list,
            offset: state.offset(),
        },
    );
}

pub(super) fn draw_select_list(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    items: Vec<ratatui::widgets::ListItem<'static>>,
    selected: Option<usize>,
    list: HitList,
    marker: &'static str,
) {
    let mut state = ListState::default();
    state.select(selected);
    frame.render_stateful_widget(
        ratatui::widgets::List::new(items)
            .highlight_style(format::selection_style())
            .highlight_symbol(marker),
        area,
        &mut state,
    );
    record_list_hits(app, area, &state, list);
}

pub(super) const UTILITY_BODY_ROWS: u16 = 22;

pub(super) const UTILITY_TOO_SMALL: &str = "Esc closes.";

pub(super) const SELECT_MARKER: &str = "> ";

pub(super) fn body_row(body: Rect, offset: u16) -> Option<Rect> {
    (offset < body.height).then(|| Rect {
        y: body.y + offset,
        height: 1,
        ..body
    })
}

pub(super) fn draw_body_line(frame: &mut Frame, body: Rect, offset: u16, line: Line<'static>) {
    if let Some(rect) = body_row(body, offset) {
        frame.render_widget(Paragraph::new(line), rect);
    }
}

pub(super) fn section_line(label: &str, content: u16) -> Line<'static> {
    Line::from(Span::styled(
        format::pad_or_clip(label, usize::from(content)),
        format::bold(),
    ))
}

/// The text of the selected row, in the rows that `list_rows` keeps for it.
pub(super) fn draw_detail(
    frame: &mut Frame,
    app: &App,
    body: Rect,
    label: &str,
    text: &str,
    view: &FormViewport,
) {
    let area = Rect {
        y: body.bottom() - DETAIL_ROWS,
        height: DETAIL_ROWS,
        ..body
    };
    draw_body_line(frame, area, 0, section_line(label, body.width));
    let lines = wrap_cells(text, usize::from(body.width))
        .into_iter()
        .map(Line::from)
        .collect();
    let text_area = Rect {
        y: area.y + 1,
        height: DETAIL_ROWS - 1,
        ..area
    };
    draw_scrolled_body(frame, app, text_area, lines, view);
}

pub(super) const DETAIL_ROWS: u16 = 3;

pub(super) fn list_rows(body: Rect) -> (u16, u16) {
    let detail = if body.height >= DETAIL_ROWS + 3 {
        DETAIL_ROWS
    } else {
        0
    };
    (body.height.saturating_sub(1 + detail), detail)
}

pub(in crate::tui::ui) fn wrapped_rows(text: &str, width: u16) -> u16 {
    let width = width.max(1) as usize;
    let mut rows: usize = 1;
    let mut current: usize = 0;
    let mut rest = text.trim_end();
    while !rest.is_empty() {
        let start = rest.trim_start();
        let gap = rest[..rest.len() - start.len()].chars().count();
        let (word, tail) = start.split_at(start.find(char::is_whitespace).unwrap_or(start.len()));
        let word_len = format::display_width(word);
        let mut end = current + gap + word_len;
        if end > width && current != 0 {
            // The wrap takes the spaces that fit on the row and one more. The
            // others indent the next row.
            rows += 1;
            end = gap.saturating_sub(width - current + 1) + word_len;
        }
        let extra = end.div_ceil(width).saturating_sub(1);
        rows += extra;
        current = end - extra * width;
        rest = tail;
    }
    u16::try_from(rows).unwrap_or(u16::MAX)
}

#[cfg(test)]
mod wrap_tests {
    use super::wrapped_rows;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use ratatui::widgets::{Paragraph, Widget, Wrap};

    /// The rows ratatui itself draws `text` on.
    fn drawn_rows(text: &str, width: u16) -> u16 {
        let area = Rect::new(0, 0, width, 200);
        let mut buffer = Buffer::empty(area);
        Paragraph::new(text)
            .wrap(Wrap { trim: false })
            .render(area, &mut buffer);
        (0..area.height)
            .rev()
            .find(|&y| (0..width).any(|x| buffer[(x, y)].symbol() != " "))
            .map_or(1, |y| y + 1)
    }

    #[test]
    fn the_count_is_what_ratatui_draws() {
        for text in [
            "  NSE:GOLDBEES  BUY · ••••• · CNC · LIMIT · @ 72.25 · trigger 0",
            "Reason: Trigger is disabled due to: 'one  two   three'.",
            "    indented averyveryverylongwordthatneedsmanyrows and more ",
        ] {
            for width in 5..90 {
                assert_eq!(
                    wrapped_rows(text, width),
                    drawn_rows(text, width),
                    "width {width}: {text}"
                );
            }
        }
    }

    #[test]
    fn word_wrap_beats_char_density() {
        assert_eq!(wrapped_rows("12345 12345 12345", 10), 3);
    }

    #[test]
    fn long_word_spans_ceil_len_over_width() {
        assert_eq!(wrapped_rows(&"a".repeat(25), 10), 3);
        assert_eq!(wrapped_rows(&"b".repeat(10), 10), 1);
        assert_eq!(wrapped_rows(&"c".repeat(11), 10), 2);
    }

    #[test]
    fn realistic_reason_never_under_counts() {
        let reason = "Insufficient funds. Your available margin is 1,234.50 but \
                      this CNC order needs 5,678.90, reduce the quantity or add funds.";
        let width: u16 = 56;
        let char_density = u16::try_from(reason.chars().count())
            .unwrap()
            .div_ceil(width);
        assert!(
            wrapped_rows(reason, width) >= char_density,
            "word-wrap must never under-count vs the char-density estimate"
        );
    }

    #[test]
    fn blank_line_is_one_row() {
        assert_eq!(wrapped_rows("", 10), 1);
        assert_eq!(wrapped_rows("   ", 10), 1);
    }
}
