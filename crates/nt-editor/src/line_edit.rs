//! One line of text with a cursor: what's typed in a search, a command or
//! a name. Moves and deletions go by character or by word.

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineEdit {
    text: String,
    /// As a char index.
    cursor: usize,
}

impl LineEdit {
    /// With `text`, the cursor at its end.
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let cursor = text.chars().count();
        Self { text, cursor }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The text before and after the cursor.
    pub fn split(&self) -> (&str, &str) {
        self.text.split_at(self.byte_at(self.cursor))
    }

    /// Types `text` at the cursor.
    pub fn insert(&mut self, text: &str) {
        let byte = self.byte_at(self.cursor);
        self.text.insert_str(byte, text);
        self.cursor += text.chars().count();
    }

    pub fn move_left(&mut self, by_word: bool) {
        self.cursor = if by_word { self.word_start() } else { self.cursor.saturating_sub(1) };
    }

    pub fn move_right(&mut self, by_word: bool) {
        self.cursor = if by_word { self.word_end() } else { (self.cursor + 1).min(self.len()) };
    }

    pub fn move_to_start(&mut self) {
        self.cursor = 0;
    }

    pub fn move_to_end(&mut self) {
        self.cursor = self.len();
    }

    /// Deletes the character (or word) before the cursor.
    pub fn backspace(&mut self, by_word: bool) {
        let end = self.cursor;
        self.move_left(by_word);
        self.remove(self.cursor, end);
    }

    /// Deletes the character (or word) after the cursor.
    pub fn delete(&mut self, by_word: bool) {
        let end = if by_word { self.word_end() } else { (self.cursor + 1).min(self.len()) };
        self.remove(self.cursor, end);
    }

    /// Deletes everything before the cursor.
    pub fn delete_to_start(&mut self) {
        self.remove(0, self.cursor);
    }

    fn len(&self) -> usize {
        self.text.chars().count()
    }

    fn byte_at(&self, index: usize) -> usize {
        self.text.char_indices().nth(index).map_or(self.text.len(), |(byte, _)| byte)
    }

    fn remove(&mut self, start: usize, end: usize) {
        let (from, to) = (self.byte_at(start), self.byte_at(end));
        self.text.replace_range(from..to, "");
        self.cursor = start;
    }

    /// Where the word before the cursor starts.
    fn word_start(&self) -> usize {
        let chars: Vec<char> = self.text.chars().collect();
        let mut index = self.cursor;
        while index > 0 && chars[index - 1].is_whitespace() {
            index -= 1;
        }
        while index > 0 && !chars[index - 1].is_whitespace() {
            index -= 1;
        }
        index
    }

    /// Where the word after the cursor ends.
    fn word_end(&self) -> usize {
        let chars: Vec<char> = self.text.chars().collect();
        let mut index = self.cursor;
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        while index < chars.len() && !chars[index].is_whitespace() {
            index += 1;
        }
        index
    }
}
