//! Tables whose rows sit under group headers. The cursor counts list rows
//! only, so a header is never selected as a row.

use crate::tui::format;
use crate::tui::ui::columns::{ColumnFit, TableLayout};
use crate::tui::ui::pane::PaneHits;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Row};
use std::cell::Cell as Shared;
use std::ops::Range;

/// Where one group is in the drawn table. `list` rows count what the cursor
/// moves over; `drawn` rows count the headers too.
struct Group {
    list: usize,
    len: usize,
    /// The drawn row where the group starts: its header, if it has one.
    top: usize,
    /// The drawn row of its first list row.
    drawn: usize,
    /// Whether the list rows are drawn, and not only the header.
    open: bool,
}

#[derive(Default)]
pub(super) struct GroupedRows {
    rows: Vec<Row<'static>>,
    groups: Vec<Group>,
    len: usize,
}

impl GroupedRows {
    /// Adds a group. A closed one draws only its header.
    pub(super) fn push(
        &mut self,
        header: Option<Row<'static>>,
        open: bool,
        members: impl ExactSizeIterator<Item = Row<'static>>,
    ) {
        let len = members.len();
        let top = self.rows.len();
        self.rows.extend(header);
        self.groups.push(Group {
            list: self.len,
            len,
            top,
            drawn: self.rows.len(),
            open,
        });
        if open {
            self.rows.extend(members);
        }
        self.len += len;
    }

    /// The number of drawn rows, headers included.
    pub(super) fn count(&self) -> usize {
        self.rows.len()
    }

    /// Takes the drawn rows. The groups stay, to place the cursor and clicks.
    pub(super) fn take_rows(&mut self) -> Vec<Row<'static>> {
        std::mem::take(&mut self.rows)
    }

    /// The drawn row of list row `selected`: its header in a closed group.
    pub(super) fn cursor(&self, selected: usize, viewport: &Shared<usize>) -> Option<usize> {
        let group = self
            .groups
            .iter()
            .find(|group| selected < group.list + group.len)?;
        if !group.open {
            return Some(group.top);
        }
        let row = group.drawn + selected - group.list;
        if selected == group.list {
            // Scrolling up to a group's first row shows its header.
            viewport.set(viewport.get().min(group.top));
        }
        Some(row)
    }

    /// Records click targets for the rows drawn in `rect`, whose first row is
    /// row `offset` of the table. A header gets none, so a click on one cannot
    /// pick a row. In a closed group a click on the header picks the group.
    pub(super) fn push_hits(&self, hits: &PaneHits<'_>, rect: Rect, offset: usize) {
        let cells = |rows: usize| u16::try_from(rows).unwrap_or(u16::MAX);
        let bottom = offset + usize::from(rect.height);
        for group in &self.groups {
            let (first, len) = if group.open {
                (group.drawn, group.len)
            } else {
                (group.top, group.drawn - group.top)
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
}

/// A header's label and row count, across the shown columns of `columns`.
pub(super) fn header_cell(
    prefix: &str,
    label: &str,
    label_style: Style,
    count: usize,
    columns: Range<usize>,
    fit: &ColumnFit,
    layout: &TableLayout,
) -> Cell<'static> {
    let widths: Vec<u16> = columns
        .filter(|&idx| fit.shows(idx))
        .map(|idx| layout.width(idx))
        .collect();
    let span = u16::try_from(widths.len()).unwrap_or(u16::MAX);
    let width = widths.iter().sum::<u16>() + layout.spacing * span.saturating_sub(1);
    let count = format!(" ({count})");
    let room = usize::from(width)
        .saturating_sub(count.len())
        .saturating_sub(format::display_width(prefix));
    let label = if format::display_width(label) > room {
        format::pad_or_clip(label, room)
    } else {
        label.to_string()
    };
    Cell::from(Line::from(vec![
        Span::styled(prefix.to_string(), format::bold()),
        Span::styled(label, label_style),
        Span::styled(count, format::dim()),
    ]))
    .column_span(span)
}
