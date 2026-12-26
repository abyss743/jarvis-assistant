//! A small single-line text field: caret, selection, word jumps and a length limit.
//!
//! It holds no GUI code, so all of its behaviour is covered by ordinary unit tests.
//! Positions are counted in `char`s, so accents and emoji are single steps.

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextField {
    chars: Vec<char>,
    caret: usize,
    /// The fixed end of a selection. The moving end is the caret.
    anchor: Option<usize>,
    max_len: usize,
}

/// What to draw: the text split around the selection, clipped to a window of the line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub before: String,
    pub selected: String,
    pub after: String,
    /// The caret is drawn after the selected text (the selection grew rightwards).
    pub caret_after_selection: bool,
    pub clipped_left: bool,
    pub clipped_right: bool,
}

impl TextField {
    pub fn new(max_len: usize) -> Self {
        TextField { max_len, ..Default::default() }
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    /// The selected range as (start, end), if anything is selected.
    pub fn selection(&self) -> Option<(usize, usize)> {
        let a = self.anchor?;
        (a != self.caret).then(|| (a.min(self.caret), a.max(self.caret)))
    }

    pub fn selected_text(&self) -> Option<String> {
        self.selection().map(|(s, e)| self.chars[s..e].iter().collect())
    }

    pub fn clear(&mut self) {
        self.chars.clear();
        self.caret = 0;
        self.anchor = None;
    }

    /// Return the text and empty the field.
    pub fn take(&mut self) -> String {
        let text = self.text();
        self.clear();
        text
    }

    fn delete_selection(&mut self) -> bool {
        if let Some((s, e)) = self.selection() {
            self.chars.drain(s..e);
            self.caret = s;
            self.anchor = None;
            true
        } else {
            self.anchor = None;
            false
        }
    }

    /// Type or paste. Replaces the selection. Line breaks and tabs become spaces and other
    /// control characters are dropped. Returns false if the length limit cut the text short.
    pub fn insert(&mut self, s: &str) -> bool {
        self.delete_selection();
        // Line breaks are kept (a pasted document keeps its paragraphs); tabs become spaces and
        // other control characters are dropped.
        let normalized = s.replace("\r\n", "\n").replace('\r', "\n");
        let clean: Vec<char> = normalized
            .chars()
            .filter_map(|c| match c {
                '\n' => Some('\n'),
                '\t' => Some(' '),
                c if c.is_control() => None,
                c => Some(c),
            })
            .collect();
        let room = self.max_len.saturating_sub(self.chars.len());
        let fits = clean.len() <= room;
        let take = clean.len().min(room);
        // One splice, not one insert per character: a large paste stays instant.
        self.chars.splice(self.caret..self.caret, clean.into_iter().take(take));
        self.caret += take;
        fits
    }

    fn prev_word(&self, from: usize) -> usize {
        let mut i = from;
        while i > 0 && self.chars[i - 1].is_whitespace() {
            i -= 1;
        }
        while i > 0 && !self.chars[i - 1].is_whitespace() {
            i -= 1;
        }
        i
    }

    fn next_word(&self, from: usize) -> usize {
        let mut i = from;
        while i < self.chars.len() && !self.chars[i].is_whitespace() {
            i += 1;
        }
        while i < self.chars.len() && self.chars[i].is_whitespace() {
            i += 1;
        }
        i
    }

    /// Backspace, or Ctrl+Backspace to remove the previous word.
    pub fn backspace(&mut self, word: bool) {
        if self.delete_selection() {
            return;
        }
        let start = if word { self.prev_word(self.caret) } else { self.caret.saturating_sub(1) };
        self.chars.drain(start..self.caret);
        self.caret = start;
    }

    /// Delete, or Ctrl+Delete to remove the next word.
    pub fn delete(&mut self, word: bool) {
        if self.delete_selection() {
            return;
        }
        let end = if word { self.next_word(self.caret) } else { (self.caret + 1).min(self.chars.len()) };
        self.chars.drain(self.caret..end);
    }

    /// Move the caret. With `shift` the selection grows. Without it, an existing selection
    /// collapses to its near edge, like every text box.
    fn move_to(&mut self, target: usize, shift: bool, collapse_to: Option<usize>) {
        if shift {
            if self.anchor.is_none() {
                self.anchor = Some(self.caret);
            }
            self.caret = target.min(self.chars.len());
            if self.anchor == Some(self.caret) {
                self.anchor = None;
            }
        } else if let (Some((s, e)), Some(side)) = (self.selection(), collapse_to) {
            self.caret = if side == 0 { s } else { e };
            self.anchor = None;
        } else {
            self.caret = target.min(self.chars.len());
            self.anchor = None;
        }
    }

    pub fn left(&mut self, shift: bool, word: bool) {
        let target = if word { self.prev_word(self.caret) } else { self.caret.saturating_sub(1) };
        self.move_to(target, shift, if word { None } else { Some(0) });
    }

    pub fn right(&mut self, shift: bool, word: bool) {
        let target = if word { self.next_word(self.caret) } else { self.caret + 1 };
        self.move_to(target, shift, if word { None } else { Some(1) });
    }

    pub fn home(&mut self, shift: bool) {
        self.move_to(0, shift, None);
    }

    pub fn end(&mut self, shift: bool) {
        self.move_to(self.chars.len(), shift, None);
    }

    pub fn select_all(&mut self) {
        if self.chars.is_empty() {
            return;
        }
        self.anchor = Some(0);
        self.caret = self.chars.len();
    }

    /// Remove and return the selected text (Ctrl+X).
    pub fn cut(&mut self) -> Option<String> {
        let text = self.selected_text()?;
        self.delete_selection();
        Some(text)
    }

    /// The part of the line to draw, at most `max` characters wide, always including the caret.
    pub fn view(&self, max: usize) -> View {
        let len = self.chars.len();
        let (start, end) = if len <= max {
            (0, len)
        } else {
            let mut start = self.caret.saturating_sub(max * 3 / 4);
            let end = (start + max).min(len);
            start = end.saturating_sub(max);
            (start, end)
        };
        let (sel_s, sel_e) = match self.selection() {
            Some((s, e)) => (s.clamp(start, end), e.clamp(start, end)),
            None => (self.caret.clamp(start, end), self.caret.clamp(start, end)),
        };
        let slice = |a: usize, b: usize| self.chars[a..b].iter().collect::<String>();
        View {
            before: slice(start, sel_s),
            selected: slice(sel_s, sel_e),
            after: slice(sel_e, end),
            caret_after_selection: self.anchor.map(|a| a < self.caret).unwrap_or(false),
            clipped_left: start > 0,
            clipped_right: end < len,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(s: &str) -> TextField {
        let mut f = TextField::new(500);
        f.insert(s);
        f
    }

    #[test]
    fn spaces_are_typed_like_any_other_character() {
        let mut f = TextField::new(500);
        for part in ["set", " ", "a", " ", "timer", " ", "for", " ", "10", " ", "seconds"] {
            f.insert(part);
        }
        assert_eq!(f.text(), "set a timer for 10 seconds");
        assert_eq!(f.caret(), 26);
    }

    #[test]
    fn backspace_and_delete_work_at_the_edges() {
        let mut f = typed("abc");
        f.backspace(false);
        assert_eq!(f.text(), "ab");
        f.home(false);
        f.backspace(false);
        assert_eq!(f.text(), "ab", "nothing before the caret");
        f.delete(false);
        assert_eq!(f.text(), "b");
        f.end(false);
        f.delete(false);
        assert_eq!(f.text(), "b", "nothing after the caret");
    }

    #[test]
    fn unicode_counts_as_single_steps() {
        let mut f = typed("café 🙂");
        assert_eq!(f.len(), 6);
        f.backspace(false);
        f.backspace(false);
        assert_eq!(f.text(), "café");
        f.left(false, false);
        f.insert("X");
        assert_eq!(f.text(), "cafXé");
    }

    #[test]
    fn select_all_then_type_replaces_everything() {
        let mut f = typed("old text");
        f.select_all();
        assert_eq!(f.selected_text().as_deref(), Some("old text"));
        f.insert("new");
        assert_eq!(f.text(), "new");
        assert_eq!(f.selection(), None);
    }

    #[test]
    fn select_all_on_an_empty_field_is_harmless() {
        let mut f = TextField::new(10);
        f.select_all();
        assert_eq!(f.selection(), None);
        assert_eq!(f.cut(), None);
    }

    #[test]
    fn cut_returns_the_selection_and_removes_it() {
        let mut f = typed("hello world");
        f.home(false);
        for _ in 0..5 {
            f.right(true, false);
        }
        assert_eq!(f.selected_text().as_deref(), Some("hello"));
        assert_eq!(f.cut().as_deref(), Some("hello"));
        assert_eq!(f.text(), " world");
        assert_eq!(f.caret(), 0);
        assert_eq!(f.cut(), None);
    }

    #[test]
    fn shift_arrows_grow_and_shrink_the_selection() {
        let mut f = typed("abcdef");
        f.left(true, false);
        f.left(true, false);
        assert_eq!(f.selected_text().as_deref(), Some("ef"));
        f.right(true, false);
        assert_eq!(f.selected_text().as_deref(), Some("f"));
        f.right(true, false);
        assert_eq!(f.selection(), None, "shrinking back to the anchor clears it");
    }

    #[test]
    fn plain_arrows_collapse_a_selection_to_its_edge() {
        let mut f = typed("abcdef");
        f.home(false);
        f.right(false, false);
        f.right(true, false);
        f.right(true, false);
        assert_eq!(f.selection(), Some((1, 3)));
        f.left(false, false);
        assert_eq!((f.caret(), f.selection()), (1, None));
        f.right(true, false);
        f.right(true, false);
        f.right(false, false);
        assert_eq!((f.caret(), f.selection()), (3, None));
    }

    #[test]
    fn home_and_end_with_shift_select_to_the_edges() {
        let mut f = typed("one two");
        f.left(false, true);
        f.end(true);
        assert_eq!(f.selected_text().as_deref(), Some("two"));
        f.home(true);
        assert_eq!(f.selected_text().as_deref(), Some("one "), "anchor was at the start of 'two'");
    }

    #[test]
    fn word_jumps_and_word_deletes() {
        let mut f = typed("set a timer for ten minutes");
        f.left(false, true);
        assert_eq!(f.caret(), 20, "start of 'minutes'");
        f.left(false, true);
        assert_eq!(f.caret(), 16, "start of 'ten'");
        f.right(false, true);
        assert_eq!(f.caret(), 20, "start of the next word");
        f.end(false);
        f.backspace(true);
        assert_eq!(f.text(), "set a timer for ten ");
        f.backspace(true);
        assert_eq!(f.text(), "set a timer for ");
        f.home(false);
        f.delete(true);
        assert_eq!(f.text(), "a timer for ");
    }

    #[test]
    fn shift_ctrl_arrows_select_whole_words() {
        let mut f = typed("alpha beta gamma");
        f.left(true, true);
        assert_eq!(f.selected_text().as_deref(), Some("gamma"));
        f.left(true, true);
        assert_eq!(f.selected_text().as_deref(), Some("beta gamma"));
    }

    #[test]
    fn line_breaks_are_kept_tabs_become_spaces_and_control_characters_vanish() {
        let mut f = TextField::new(100);
        let complete = f.insert("one\ntwo\r\nthree\rfour\tfive\u{0}\u{7}");
        assert!(complete);
        assert_eq!(f.text(), "one\ntwo\nthree\nfour five", "CRLF and CR become one line break each");
    }

    #[test]
    fn a_fifty_thousand_character_paste_is_instant_and_lands_in_the_right_place() {
        let mut f = TextField::new(50_000);
        f.insert("start end");
        for _ in 0..3 {
            f.left(false, false); // three single steps: the caret sits between "start " and "end"
        }
        let block = "abcdefghij".repeat(4_000); // 40,000 characters
        let began = std::time::Instant::now();
        assert!(f.insert(&block));
        assert!(began.elapsed() < std::time::Duration::from_secs(1), "took {:?}", began.elapsed());
        assert_eq!(f.text().chars().count(), 40_009);
        assert!(f.text().starts_with("start abcdefghij") && f.text().ends_with("end"));
        assert_eq!(f.caret(), 6 + 40_000, "the caret ends after what was pasted");
    }

    #[test]
    fn the_fifty_thousand_limit_cuts_and_says_so() {
        let mut f = TextField::new(50_000);
        assert!(!f.insert(&"x".repeat(60_000)));
        assert_eq!(f.text().chars().count(), 50_000);
        assert!(!f.insert("more"), "a full box accepts nothing more");
    }

    #[test]
    fn copying_a_selection_keeps_its_line_breaks() {
        let mut f = TextField::new(100);
        f.insert("first\nsecond");
        f.select_all();
        assert_eq!(f.selected_text().as_deref(), Some("first\nsecond"));
    }

    #[test]
    fn the_length_limit_cuts_pastes_and_says_so() {
        let mut f = TextField::new(10);
        assert!(f.insert("hello"));
        assert!(!f.insert("world and more"), "too long reports false");
        assert_eq!(f.text(), "helloworld");
        assert!(!f.insert("x"));
        assert_eq!(f.len(), 10);
        f.select_all();
        assert!(f.insert("replaced"), "replacing the selection frees the room");
        assert_eq!(f.text(), "replaced");
    }

    #[test]
    fn typing_in_the_middle_keeps_the_caret_in_place() {
        let mut f = typed("held");
        f.left(false, false);
        f.left(false, false);
        f.insert("llo wor");
        assert_eq!(f.text(), "hello world");
        assert_eq!(f.caret(), 9, "the caret stays right after what was typed");
    }

    #[test]
    fn take_returns_the_text_and_empties_the_field() {
        let mut f = typed("send this");
        assert_eq!(f.take(), "send this");
        assert!(f.is_empty());
        assert_eq!((f.caret(), f.selection()), (0, None));
    }

    #[test]
    fn view_splits_around_the_selection() {
        let mut f = typed("abcdef");
        let v = f.view(50);
        assert_eq!((v.before.as_str(), v.selected.as_str(), v.after.as_str()), ("abcdef", "", ""));
        f.left(false, false);
        f.left(false, false);
        let v = f.view(50);
        assert_eq!((v.before.as_str(), v.after.as_str()), ("abcd", "ef"));
        f.right(true, false);
        let v = f.view(50);
        assert_eq!((v.before.as_str(), v.selected.as_str(), v.after.as_str()), ("abcd", "e", "f"));
        assert!(v.caret_after_selection);
        f.home(true);
        let v = f.view(50);
        assert_eq!(v.selected, "abcd");
        assert!(!v.caret_after_selection);
    }

    #[test]
    fn view_windows_long_lines_around_the_caret() {
        let text: String = (0..200).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
        let mut f = typed(&text);
        let v = f.view(40);
        assert!(v.clipped_left && !v.clipped_right);
        assert_eq!(v.before.chars().count() + v.selected.chars().count() + v.after.chars().count(), 40);
        assert!(text.ends_with(&v.before), "the end of the line, where the caret is, stays visible");
        f.home(false);
        let v = f.view(40);
        assert!(!v.clipped_left && v.clipped_right);
        assert_eq!(v.before, "");
        f.right(false, false);
        for _ in 0..99 {
            f.right(false, false);
        }
        let v = f.view(40);
        assert!(v.clipped_left && v.clipped_right);
        assert!(!v.before.is_empty() && !v.after.is_empty(), "caret sits inside the window");
    }
}
