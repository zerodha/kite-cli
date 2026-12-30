use crate::tui::event::is_text_key;
use crate::tui::format;
use crate::tui::notes::{byte_of, next_grapheme_column, previous_grapheme_column};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::Style;
use ratatui::text::Span;
use std::ops::Deref;

/// One line of text with a cursor, as typed into a search or a command.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextInput {
    text: String,
    /// In characters. Moving it lands between graphemes, but typing can leave it inside
    /// one, when what was typed joins the text after it.
    cursor: usize,
}

impl TextInput {
    /// Takes a key that edits the text or moves the cursor. Says whether the text changed.
    pub fn key(&mut self, key: KeyEvent) -> bool {
        let before = self.text.len();
        match key.code {
            KeyCode::Left => self.cursor = previous_grapheme_column(&self.text, self.cursor),
            KeyCode::Right => self.cursor = next_grapheme_column(&self.text, self.cursor),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.text.chars().count(),
            KeyCode::Backspace => {
                let end = self.cursor;
                self.cursor = previous_grapheme_column(&self.text, end);
                self.remove(self.cursor, end);
            }
            KeyCode::Delete => {
                self.remove(self.cursor, next_grapheme_column(&self.text, self.cursor));
            }
            KeyCode::Char(character) if is_text_key(key) => self.insert(character),
            _ => {}
        }
        self.text.len() != before
    }

    pub fn insert(&mut self, character: char) {
        self.text
            .insert(byte_of(&self.text, self.cursor), character);
        self.cursor += 1;
    }

    /// Drops this character from the start of the text, up to the cursor. The last
    /// character of the text stays.
    pub fn trim_start(&mut self, character: char) {
        while self.cursor > 0
            && self.text.starts_with(character)
            && self.text.len() > character.len_utf8()
        {
            self.text.remove(0);
            self.cursor -= 1;
        }
    }

    /// The same input with a dot for every character, for a password.
    pub fn masked(&self) -> Self {
        Self {
            text: "•".repeat(self.text.chars().count()),
            cursor: self.cursor,
        }
    }

    fn remove(&mut self, from: usize, to: usize) {
        self.text
            .drain(byte_of(&self.text, from)..byte_of(&self.text, to));
    }

    /// The part of the text that fits in `width` cells, with the cursor in it. It is
    /// the end of the text, until the cursor moves left of that.
    pub fn spans(&self, width: u16) -> Vec<Span<'static>> {
        let width = usize::from(width);
        let raw = Span::raw(self.text.as_str());
        let mut cells: Vec<&str> = raw
            .styled_graphemes(Style::default())
            .map(|grapheme| grapheme.symbol)
            .collect();
        // Where the cursor is after the last character.
        cells.push(" ");
        let mut column = 0;
        let caret = cells
            .iter()
            .position(|symbol| {
                column += symbol.chars().count();
                column > self.cursor
            })
            .unwrap_or(cells.len() - 1);

        let back = |from: usize, room: usize| {
            let mut used = 0;
            cells[..from]
                .iter()
                .rev()
                .take_while(|symbol| {
                    used += format::grapheme_width(symbol);
                    used <= room
                })
                .count()
        };
        let mut start = cells.len() - back(cells.len(), width);
        if caret < start {
            let room = width.saturating_sub(format::grapheme_width(cells[caret]));
            start = caret - back(caret, room.min(width / 4));
        }
        let mut used = 0;
        let shown = cells[start..]
            .iter()
            .take_while(|symbol| {
                used += format::grapheme_width(symbol);
                used <= width
            })
            .count();
        let end = start + shown;
        if caret < start || caret >= end {
            return Vec::new();
        }
        vec![
            Span::raw(cells[start..caret].concat()),
            Span::styled(
                cells[caret].to_string(),
                format::filled_style(format::accent()),
            ),
            Span::raw(cells[caret + 1..end].concat()),
        ]
    }
}

impl Deref for TextInput {
    type Target = str;

    fn deref(&self) -> &str {
        &self.text
    }
}

impl From<String> for TextInput {
    fn from(text: String) -> Self {
        let cursor = text.chars().count();
        Self { text, cursor }
    }
}

impl From<&str> for TextInput {
    fn from(text: &str) -> Self {
        text.to_string().into()
    }
}

impl PartialEq<&str> for TextInput {
    fn eq(&self, other: &&str) -> bool {
        self.text == *other
    }
}

#[cfg(test)]
mod tests {
    use super::TextInput;
    use crate::tui::format;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn press(input: &mut TextInput, codes: &[KeyCode]) -> bool {
        codes.iter().fold(false, |_, code| {
            input.key(KeyEvent::new(*code, KeyModifiers::NONE))
        })
    }

    /// The row as drawn, with the character under the cursor in brackets.
    fn drawn(input: &TextInput, width: u16) -> String {
        let spans = input.spans(width);
        format!(
            "{}[{}]{}",
            spans[0].content, spans[1].content, spans[2].content
        )
    }

    #[test]
    fn keys_edit_at_the_cursor() {
        use KeyCode::{Backspace, Char, Delete, End, Home, Left, Right};
        for (keys, text, changed) in [
            (&[Left, Char('x')][..], "ab1xZ", true),
            (&[Home, Char('x')], "xab1Z", true),
            (&[Home, Delete], "b1Z", true),
            (&[Home, Right, Delete], "a1Z", true),
            (&[Left, Backspace], "abZ", true),
            (&[Home, End, Char('x')], "ab1Zx", true),
            (&[Home, Backspace], "ab1Z", false),
            (&[Delete], "ab1Z", false),
            (&[Left], "ab1Z", false),
            (&[Right, Right], "ab1Z", false),
        ] {
            let mut input = TextInput::from("ab1Z");
            assert_eq!(press(&mut input, keys), changed, "{keys:?}");
            assert_eq!(input, text, "{keys:?}");
        }
    }

    #[test]
    fn a_character_of_several_code_points_is_one_step() {
        use KeyCode::{Backspace, Delete, Home, Left};
        let mut input = TextInput::from("ae\u{301}👩‍💻");
        press(&mut input, &[Left, Backspace]);
        assert_eq!(input, "a👩‍💻");
        press(&mut input, &[Home, KeyCode::Right, Delete]);
        assert_eq!(input, "a");
    }

    #[test]
    fn typed_text_stays_in_order_when_it_joins_the_text_after_it() {
        for (after, typed) in [
            ("म", "स्ते"),
            ("🇺🇸", "🇮🇳"),
            ("💻", "👩\u{200d}🚀"),
            ("\u{301}b", "ax"),
        ] {
            let mut input = TextInput::from(after);
            press(&mut input, &[KeyCode::Home]);
            for character in typed.chars() {
                press(&mut input, &[KeyCode::Char(character)]);
            }
            assert_eq!(input, format!("{typed}{after}").as_str());
        }
    }

    #[test]
    fn a_masked_text_keeps_its_length_and_cursor() {
        let mut input = TextInput::from("hunter2");
        press(&mut input, &[KeyCode::Left; 2]);
        assert_eq!(drawn(&input.masked(), 20), "•••••[•]• ");
    }

    #[test]
    fn the_cursor_stays_in_view() {
        use KeyCode::{Home, Left};
        let mut input = TextInput::from("0123456789");
        assert_eq!(drawn(&input, 20), "0123456789[ ]");
        assert_eq!(drawn(&input, 6), "56789[ ]");
        press(&mut input, &[Left; 5]);
        assert_eq!(drawn(&input, 6), "[5]6789 ");
        press(&mut input, &[Left]);
        assert_eq!(drawn(&input, 6), "3[4]5678");
        press(&mut input, &[Home]);
        assert_eq!(drawn(&input, 6), "[0]12345");
    }

    #[test]
    fn a_wide_character_under_the_cursor_is_drawn_in_a_narrow_box() {
        // Four cells wide, so there is no room for the character before it.
        let mut input = TextInput::from("b💻🏽cde");
        press(&mut input, &[KeyCode::Left; 4]);
        assert_eq!(drawn(&input, 4), "[💻🏽]");
    }

    #[test]
    fn the_cursor_marks_the_whole_character_it_is_inside() {
        let mut input = TextInput::from("\u{301}b");
        press(&mut input, &[KeyCode::Home, KeyCode::Char('a')]);
        assert_eq!(drawn(&input, 9), "[a\u{301}]b ");
    }

    #[test]
    fn no_row_is_wider_than_its_box() {
        for text in [
            "",
            "abc",
            "नमस्ते",
            "日本語テキスト",
            "👩‍💻👩‍💻👩‍💻",
            "e\u{301}e\u{301}e\u{301}e\u{301}",
        ] {
            let mut input = TextInput::from(text);
            for _ in 0..=text.chars().count() {
                for width in 0..12u16 {
                    let spans = input.spans(width);
                    let cells: usize = spans
                        .iter()
                        .map(|span| format::display_width(&span.content))
                        .sum();
                    assert!(cells <= usize::from(width), "{text:?} in {width}");
                    assert!(
                        width < 2 || spans.len() == 3,
                        "{text:?} in {width}: no cursor"
                    );
                }
                press(&mut input, &[KeyCode::Left]);
            }
        }
    }
}
