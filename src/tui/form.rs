use crate::tui::app::{AlertFormFocus, AtoItemFocus};
use crate::tui::ticket::{ConversionField, TicketField};
use crossterm::event::{KeyCode, KeyEvent};
use std::cell::Cell;
use std::time::Duration;
use tokio::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormIssue<F> {
    pub field: Option<F>,
    pub message: String,
}

impl<F> FormIssue<F> {
    pub fn at(field: F, message: impl Into<String>) -> Self {
        Self {
            field: Some(field),
            message: message.into(),
        }
    }

    pub fn general(message: impl Into<String>) -> Self {
        Self {
            field: None,
            message: message.into(),
        }
    }
}

/// How long a form that opened by itself is on screen before it takes a confirmation.
/// The key that sent the last form can still be down, and no keyboard waits longer
/// than this before its first repeat.
const TIME_TO_NOTICE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CameUp {
    Unseen,
    At(Instant),
}

#[derive(Debug, Default)]
pub struct FormViewport {
    scroll: Cell<u16>,
    height: Cell<u16>,
    content: Cell<u16>,
    reveal: Cell<bool>,
    drawn: Cell<bool>,
    /// For a form that opened by itself: when it was first on screen.
    came_up: Cell<Option<CameUp>>,
    unread: Cell<bool>,
    confirm: Cell<Option<(KeyEvent, u64)>>,
}

impl FormViewport {
    pub fn set_drawn(&self, drawn: bool) {
        self.drawn.set(drawn);
        if drawn {
            self.unread.set(false);
        }
    }

    /// Notes that the terminal has taken the frame that this form was drawn in. That
    /// can be long after the drawing, over a slow connection.
    pub fn on_screen(&self) {
        if self.drawn.get() && self.came_up.get() == Some(CameUp::Unseen) {
            self.came_up.set(Some(CameUp::At(Instant::now())));
        }
    }

    /// Marks a form that no key or click of the user opened.
    pub fn opened_by_itself(&self) {
        self.came_up.set(Some(CameUp::Unseen));
    }

    /// Whether the form had come up so recently at `press` that the press was likely
    /// meant for the screen before it.
    pub fn just_came_up(&self, press: Instant) -> bool {
        match self.came_up.get() {
            None => false,
            Some(CameUp::Unseen) => true,
            Some(CameUp::At(seen)) => press < seen + TIME_TO_NOTICE,
        }
    }

    /// Keys already on their way were meant for the form as it was. They have
    /// to wait until it is drawn again.
    pub fn mark_unread(&self) {
        self.unread.set(true);
    }

    pub fn unread(&self) -> bool {
        self.unread.get()
    }

    pub fn drawn(&self) -> bool {
        self.drawn.get()
    }

    /// Keeps a press that confirms this review later, unless it is dropped before.
    pub fn wait_to_confirm(&self, key: KeyEvent, id: u64) {
        self.confirm.set(Some((key, id)));
    }

    /// Takes the press that waits, if it has this `id`. Without one, takes any.
    pub fn take_confirm(&self, id: Option<u64>) -> Option<KeyEvent> {
        let (key, waiting) = self.confirm.get()?;
        if id.is_some_and(|id| id != waiting) {
            return None;
        }
        self.confirm.set(None);
        Some(key)
    }

    pub fn height(&self) -> u16 {
        self.height.get().max(1)
    }

    pub fn request_reveal(&self) {
        self.reveal.set(true);
    }

    pub fn scroll_to_end(&self) {
        // The new rows are measured on the next draw, when resolve clamps the offset.
        self.scroll.set(u16::MAX);
        self.reveal.set(false);
    }

    pub fn scroll_by(&self, delta: isize) {
        let max = self.max_scroll();
        let from = self.scroll.get().min(max);
        let next = (i64::from(from) + delta as i64).clamp(0, i64::from(max));
        self.scroll
            .set(u16::try_from(next).expect("bounded TUI value fits u16"));
        self.reveal.set(false);
    }

    pub fn page(&self, dir: i8) {
        let step =
            isize::try_from(self.height().saturating_sub(1).max(1)).expect("TUI index fits isize");
        self.scroll_by(step * isize::from(dir));
    }

    pub fn scroll_to_top(&self) {
        self.scroll.set(0);
        self.reveal.set(false);
    }

    /// The keys that scroll a text with no fields or rows to select.
    pub fn scroll_key(&self, code: KeyCode) {
        match code {
            KeyCode::Char('j') | KeyCode::Down => self.scroll_by(1),
            KeyCode::Char('k') | KeyCode::Up => self.scroll_by(-1),
            KeyCode::PageDown => self.page(1),
            KeyCode::PageUp => self.page(-1),
            KeyCode::Char('g') | KeyCode::Home => self.scroll_to_top(),
            KeyCode::Char('G') | KeyCode::End => self.scroll_to_end(),
            _ => {}
        }
    }

    fn max_scroll(&self) -> u16 {
        self.content.get().saturating_sub(self.height())
    }

    pub fn resolve(&self, content: u16, height: u16, focus: Option<(u16, u16)>) -> u16 {
        self.content.set(content);
        self.height.set(height);
        let height = height.max(1);
        let max = content.saturating_sub(height);
        let mut scroll = self.scroll.get().min(max);
        if self.reveal.replace(false)
            && let Some((top, bottom)) = focus
        {
            if top < scroll {
                scroll = top;
            } else if bottom >= scroll + height {
                scroll = bottom.saturating_sub(height - 1);
            }
            scroll = scroll.min(max);
        }
        self.scroll.set(scroll);
        scroll
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlIntent {
    Focus,
    Option(usize),
    Previous,
    Next,
}

impl ControlIntent {
    pub fn pick(self, current: usize, count: usize) -> Option<usize> {
        if count == 0 {
            return None;
        }
        let next = match self {
            ControlIntent::Option(index) if index < count => index,
            ControlIntent::Focus | ControlIntent::Option(_) => return None,
            ControlIntent::Previous => {
                (current.cast_signed() - 1).rem_euclid(count.cast_signed()) as usize
            }
            ControlIntent::Next => {
                (current.cast_signed() + 1).rem_euclid(count.cast_signed()) as usize
            }
        };
        (next != current).then_some(next)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModalField {
    Ticket(TicketField),
    Conversion(ConversionField),
    Alert(AlertFormFocus),
    AtoItem(AtoItemFocus),
}

#[cfg(test)]
mod tests {
    use super::FormViewport;

    #[test]
    fn viewport_clamps_scroll_to_the_measured_body() {
        let viewport = FormViewport::default();
        assert_eq!(viewport.resolve(20, 10, None), 0);
        viewport.scroll_by(50);
        assert_eq!(
            viewport.resolve(20, 10, None),
            10,
            "clamped to content minus height"
        );
        viewport.scroll_by(-50);
        assert_eq!(viewport.resolve(20, 10, None), 0);
    }

    #[test]
    fn a_reveal_pulls_the_focused_row_into_view_once() {
        let viewport = FormViewport::default();
        viewport.resolve(30, 10, None);
        viewport.request_reveal();
        assert_eq!(viewport.resolve(30, 10, Some((25, 26))), 17);
        viewport.scroll_by(-5);
        assert_eq!(viewport.resolve(30, 10, Some((25, 26))), 12);
    }

    #[test]
    fn a_shrinking_body_pulls_the_offset_back() {
        let viewport = FormViewport::default();
        viewport.resolve(40, 10, None);
        viewport.scroll_by(30);
        assert_eq!(viewport.resolve(12, 10, None), 2);
    }

    #[test]
    fn a_body_shorter_than_its_frame_never_scrolls() {
        let viewport = FormViewport::default();
        viewport.scroll_by(5);
        assert_eq!(viewport.resolve(4, 10, None), 0);
    }
}
