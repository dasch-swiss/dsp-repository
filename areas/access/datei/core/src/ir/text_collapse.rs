//! Whitespace-collapsing text accumulation shared by search result labels,
//! snippets and chunk labels.

/// Text with each whitespace run one space and none at its start or end,
/// up to `limit` characters.
pub struct Collapsed {
    text: String,
    /// The characters taken; `limit` once full, also when a space would
    /// have been the last.
    chars: usize,
    space: bool,
    limit: usize,
}

impl Collapsed {
    pub fn new(limit: usize) -> Self {
        Self { text: String::new(), chars: 0, space: false, limit }
    }

    /// A space before the next character that is not whitespace.
    pub fn space(&mut self) {
        self.space = true;
    }

    pub fn push(&mut self, s: &str) {
        self.extend(s.chars());
    }

    pub fn extend(&mut self, chars: impl IntoIterator<Item = char>) {
        for c in chars {
            if self.full() {
                return;
            }
            if c.is_whitespace() {
                self.space = true;
                continue;
            }
            if std::mem::take(&mut self.space) && !self.text.is_empty() {
                if self.chars + 1 == self.limit {
                    self.chars = self.limit;
                    return;
                }
                self.text.push(' ');
                self.chars += 1;
            }
            self.text.push(c);
            self.chars += 1;
        }
    }

    pub fn full(&self) -> bool {
        self.chars >= self.limit
    }

    /// Where the next character that is not whitespace goes, in Unicode
    /// scalar values.
    pub fn at(&self) -> usize {
        self.chars + usize::from(self.space && !self.text.is_empty())
    }

    /// The characters taken so far, in Unicode scalar values.
    pub fn chars(&self) -> usize {
        self.chars
    }

    pub fn into_text(self) -> String {
        self.text
    }
}
