use std::fmt;

use super::{Key, KeyboardEvent, KeyboardModifiers};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub key: Key,
    pub modifiers: KeyboardModifiers,
}

impl Shortcut {
    pub fn new(key: impl Into<Key>, modifiers: KeyboardModifiers) -> Self {
        Self {
            key: key.into(),
            modifiers,
        }
    }

    pub fn matches(&self, event: &KeyboardEvent) -> bool {
        self.modifiers == event.modifiers
            && match (&self.key, &event.key) {
                (Key::Character(a), Key::Character(b)) => a.eq_ignore_ascii_case(b),
                (a, b) => a == b,
            }
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (modifier, label) in [
            (KeyboardModifiers::CONTROL, "Ctrl"),
            (KeyboardModifiers::ALT, "Alt"),
            (KeyboardModifiers::SHIFT, "Shift"),
            (KeyboardModifiers::META, "Meta"),
        ] {
            if self.modifiers.contains(modifier) {
                write!(f, "{label}+")?;
            }
        }
        match &self.key {
            Key::Character(key) if key == " " => f.write_str("Space"),
            Key::Character(key) => f.write_str(&key.to_uppercase()),
            Key::Named(key) => write!(f, "{key}"),
            key => write!(f, "{key:?}"),
        }
    }
}
