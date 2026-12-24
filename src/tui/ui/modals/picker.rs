use super::layout::{SELECT_MARKER, draw_body_line, draw_select_list, section_line};
use crate::tui::app::{App, WorkspacePickerState};
use crate::tui::format;
use crate::tui::ui::forms;
use crate::tui::ui::{HitList, always, nav};
use crate::tui::workspace::{PaneId, WorkspaceId, Workspaces};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::ListItem;

const PICKER_TOO_SMALL: &str = "Esc closes · 1-9 still switch.";

pub(in crate::tui::ui) fn workspace_picker_footer() -> &'static forms::FormFooter {
    const {
        &forms::FormFooter {
            help: &["j/k or Up/Down Select", "1-9 Switch", "n New"],
            actions: &[
                forms::FormAction {
                    key: "Enter",
                    label: "Switch",
                    kind: forms::ActionKind::Primary,
                },
                forms::FormAction {
                    key: "Esc",
                    label: "Close",
                    kind: forms::ActionKind::Secondary,
                },
            ],
            hints: &[
                nav(&["j/k:select", "1-9:switch", "n:new"]),
                always(&["Enter:switch", "Esc:close"]),
            ],
        }
    }
}

fn picker_row(workspaces: &Workspaces, id: WorkspaceId, content: u16) -> Line<'static> {
    let panes: Vec<&str> = workspaces
        .panes(id)
        .iter()
        .copied()
        .map(PaneId::title)
        .collect();
    let widest = workspaces
        .ids()
        .into_iter()
        .map(|id| format::display_width(workspaces.title(id)))
        .max()
        .unwrap_or(0);
    let title = format::pad_or_clip(workspaces.title(id), widest + 1);
    let lead = format!("{}  {title}", id.key());
    let room = usize::from(content)
        .saturating_sub(SELECT_MARKER.len())
        .saturating_sub(format::display_width(&lead));
    Line::from(vec![
        Span::styled(lead, format::bold()),
        Span::styled(format::pad_or_clip(&panes.join(" · "), room), format::dim()),
    ])
}

pub(super) fn draw_workspace_picker(frame: &mut Frame, state: WorkspacePickerState, app: &App) {
    let ids = app.workspaces.ids();
    let rows = u16::try_from(ids.len()).unwrap_or(u16::MAX);
    let layout = forms::ModalLayout::measure(frame.area(), rows + 1);
    let Some(layout) = forms::draw_frame(
        frame,
        app,
        layout,
        "Workspaces",
        Style::default().fg(format::accent()),
        &format!("on screen: {}", app.workspaces.title(app.workspace())),
        PICKER_TOO_SMALL,
    ) else {
        return;
    };
    let body = layout.body;
    draw_body_line(
        frame,
        body,
        0,
        section_line("Switch workspace", layout.content),
    );
    let shown = body.height.saturating_sub(1).min(rows);
    if shown > 0 {
        let items: Vec<ListItem> = ids
            .iter()
            .map(|id| ListItem::new(picker_row(&app.workspaces, *id, layout.content)))
            .collect();
        let list_area = Rect {
            y: body.y + 1,
            height: shown,
            ..body
        };
        draw_select_list(
            frame,
            app,
            list_area,
            items,
            Some(state.selected.min(ids.len() - 1)),
            HitList::WorkspacePicker,
            SELECT_MARKER,
        );
    }
    forms::draw_footer(frame, app, &layout, workspace_picker_footer());
}
