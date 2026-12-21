use crate::Event;

#[derive(Default)]
pub(super) struct ImeState {
    enabled: bool,
    composing: bool,
}

impl ImeState {
    pub(super) fn enable(&mut self) -> bool {
        !std::mem::replace(&mut self.enabled, true)
    }

    pub(super) fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub(super) fn is_composing(&self) -> bool {
        self.composing
    }

    pub(super) fn disable(&mut self) -> Option<Event> {
        self.enabled = false;
        self.clear()
    }

    pub(super) fn clear(&mut self) -> Option<Event> {
        std::mem::take(&mut self.composing).then_some(Event::ClearMarkedText)
    }

    pub(super) fn preedit(
        &mut self,
        marked_text: String,
        cursor: Option<(usize, usize)>,
    ) -> Option<Event> {
        if !self.enabled {
            return None;
        }
        if marked_text.is_empty() {
            return self.clear();
        }

        // Winit exposes UTF-8 byte offsets even on Windows. The editor uses scalar columns.
        let (anchor, caret) = cursor.unwrap_or_default();
        let column = |offset| {
            marked_text[..marked_text.floor_char_boundary(offset)]
                .chars()
                .count()
        };
        let selected_range = column(anchor.min(caret))..column(anchor.max(caret));
        self.composing = true;
        Some(Event::SetMarkedText {
            marked_text,
            selected_range,
        })
    }

    pub(super) fn commit(&mut self, chars: String) -> [Option<Event>; 2] {
        // Vim must see the end of composition before it interprets the insertion. Some IMEs
        // send an empty preedit first, others commit directly without any marked text.
        [self.clear(), Some(Event::TypedCharacters { chars })]
    }
}

#[cfg(test)]
#[path = "ime_tests.rs"]
mod tests;
