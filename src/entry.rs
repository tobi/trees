//! Single-line keyboard editing shared by the studio's text and numeric fields.
use bevy::input::{
    ButtonState,
    keyboard::{Key, KeyCode, KeyboardInput},
};
use std::ops::Range;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Changed,
    Commit,
    Cancel,
    None,
}

#[derive(Default)]
pub struct Entry {
    text: String,
    // Both offsets always land on UTF-8 character boundaries.
    anchor: usize,
    caret: usize,
}

impl Entry {
    pub fn new(value: &str, select_all: bool) -> Self {
        Self {
            text: value.to_owned(),
            anchor: if select_all { 0 } else { value.len() },
            caret: value.len(),
        }
    }

    pub fn value(&self) -> &str {
        &self.text
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    fn move_to(&mut self, offset: usize, extend: bool) {
        self.caret = offset;
        if !extend {
            self.anchor = offset;
        }
    }

    fn step(&self, left: bool, word: bool) -> usize {
        if left {
            let before = &self.text[..self.caret];
            if word {
                return before
                    .trim_end()
                    .trim_end_matches(|c: char| !c.is_whitespace())
                    .len();
            }
            before.char_indices().next_back().map_or(0, |(i, _)| i)
        } else {
            let after = &self.text[self.caret..];
            if word {
                return self.text.len()
                    - after
                        .trim_start_matches(|c: char| !c.is_whitespace())
                        .trim_start()
                        .len();
            }
            self.caret + after.chars().next().map_or(0, char::len_utf8)
        }
    }

    fn replace(&mut self, input: &str) -> Outcome {
        let range = self.selection();
        let end = range.start + input.len();
        let changed = &self.text[range.clone()] != input;
        self.text.replace_range(range, input);
        self.move_to(end, false);
        if changed {
            Outcome::Changed
        } else {
            Outcome::None
        }
    }

    /// The caller owns the committed value and can discard this entry on Cancel.
    pub fn handle(&mut self, event: &KeyboardInput, ctrl: bool, shift: bool) -> Outcome {
        if event.state != ButtonState::Pressed {
            return Outcome::None;
        }
        let key = event.key_code;
        match key {
            KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Tab => return Outcome::Commit,
            KeyCode::Escape => return Outcome::Cancel,
            KeyCode::KeyA if ctrl => {
                self.anchor = 0;
                self.caret = self.text.len();
            }
            KeyCode::Home => self.move_to(0, shift),
            KeyCode::End => self.move_to(self.text.len(), shift),
            KeyCode::ArrowLeft | KeyCode::ArrowRight => {
                let left = key == KeyCode::ArrowLeft;
                let selected = self.selection();
                let target = if !shift && !selected.is_empty() {
                    if left { selected.start } else { selected.end }
                } else {
                    self.step(left, ctrl)
                };
                self.move_to(target, shift);
            }
            KeyCode::Backspace | KeyCode::NumpadBackspace | KeyCode::Delete => {
                if self.caret == self.anchor {
                    self.anchor = self.step(key != KeyCode::Delete, ctrl);
                }
                return self.replace("");
            }
            _ if !ctrl => {
                let input = event
                    .text
                    .as_deref()
                    .unwrap_or_else(|| match &event.logical_key {
                        Key::Character(s) => s.as_str(),
                        Key::Space => " ",
                        _ => "",
                    });
                let line: String = input.chars().filter(|c| !c.is_control()).collect();
                if !line.is_empty() {
                    return self.replace(&line);
                }
            }
            _ => {}
        }
        Outcome::None
    }

    /// Keep the active end of a selection on screen, even in narrow fields.
    pub fn display(&self, max_chars: usize) -> String {
        if max_chars == 0 {
            return String::new();
        }
        let range = self.selection();
        let mut shown = self.text.clone();
        let mut pos = self.text[..self.caret].chars().count();
        if !range.is_empty() {
            if self.caret == range.end {
                shown.insert_str(range.end, "]|");
                shown.insert(range.start, '[');
                pos += 2;
            } else {
                shown.insert(range.end, ']');
                shown.insert_str(range.start, "|[");
            }
        } else {
            shown.insert(self.caret, '|');
        }
        let start = pos
            .saturating_sub(max_chars / 2)
            .min(shown.chars().count().saturating_sub(max_chars));
        shown.chars().skip(start).take(max_chars).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::prelude::Entity;

    fn key(key_code: KeyCode) -> KeyboardInput {
        KeyboardInput {
            key_code,
            logical_key: Key::Shift,
            state: ButtonState::Pressed,
            text: None,
            repeat: false,
            window: Entity::PLACEHOLDER,
        }
    }

    #[test]
    fn selection_and_multibyte_replacement() {
        let mut entry = Entry::new("oak", true);
        assert_eq!(entry.display(20), "[oak]|");
        let mut input = key(KeyCode::KeyA);
        input.text = Some("雲杉\n".into());
        assert_eq!(entry.handle(&input, false, false), Outcome::Changed);
        assert_eq!(entry.value(), "雲杉");
        entry.handle(&key(KeyCode::ArrowLeft), false, true);
        assert_eq!(entry.display(20), "雲|[杉]");
        entry.handle(&key(KeyCode::Backspace), false, false);
        assert_eq!(entry.value(), "雲");
        entry.handle(&key(KeyCode::Home), false, false);
        entry.handle(&key(KeyCode::Delete), false, false);
        assert_eq!(
            entry.handle(&key(KeyCode::Backspace), false, false),
            Outcome::None
        );
        assert_eq!(entry.value(), "");
    }

    #[test]
    fn word_motion_and_selection() {
        let mut entry = Entry::new("Érable rouge", false);
        entry.handle(&key(KeyCode::ArrowLeft), true, true);
        assert_eq!(entry.display(30), "Érable |[rouge]");
        entry.handle(&key(KeyCode::ArrowLeft), false, false);
        assert_eq!(entry.display(30), "Érable |rouge");
        entry.handle(&key(KeyCode::Backspace), true, false);
        assert_eq!(entry.value(), "rouge");
        entry.handle(&key(KeyCode::ArrowRight), true, false);
        assert_eq!(entry.display(30), "rouge|");
        entry.handle(&key(KeyCode::KeyA), true, false);
        entry.handle(&key(KeyCode::Delete), false, false);
        assert_eq!(entry.value(), "");
    }

    #[test]
    fn clipping_and_commands() {
        let mut entry = Entry::new("Coigüe", true);
        for n in 1..10 {
            assert!(entry.display(n).contains('|'));
            assert!(entry.display(n).chars().count() <= n);
        }
        assert_eq!(entry.display(0), "");
        let mut event = key(KeyCode::Enter);
        assert_eq!(entry.handle(&event, false, false), Outcome::Commit);
        event.state = ButtonState::Released;
        assert_eq!(entry.handle(&event, false, false), Outcome::None);
        assert_eq!(
            entry.handle(&key(KeyCode::Escape), false, false),
            Outcome::Cancel
        );
    }
}
