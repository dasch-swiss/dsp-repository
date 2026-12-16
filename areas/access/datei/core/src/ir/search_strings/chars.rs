//! Character classes and the tokenizer.

use std::collections::HashSet;

use unicode_general_category::{get_general_category, GeneralCategory};

use super::forms::{diplomatic, normalized, Substitutions};
use super::{Span, Token};
use crate::ir::search_profile::Chars;
use crate::ir::types::NodeId;

/// What a character does to a token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharClass {
    /// Extends the current token.
    Word,
    /// Is a one-character token of its own.
    Standalone,
    /// Ends the current token.
    Separator,
    /// Dropped; the token continues across it.
    Strip,
}

/// The profile's character lists, ready to classify.
#[derive(Debug, Clone)]
pub struct CharClasses {
    standalone: HashSet<char>,
    extra_word: HashSet<char>,
    join_hyphens: HashSet<char>,
}

fn first_chars(entries: &[String]) -> HashSet<char> {
    entries.iter().filter_map(|s| s.chars().next()).collect()
}

impl CharClasses {
    pub fn new(chars: &Chars) -> Self {
        Self {
            standalone: first_chars(&chars.standalone_chars),
            extra_word: first_chars(&chars.extra_word_chars),
            join_hyphens: first_chars(&chars.join_hyphens),
        }
    }

    /// Profile lists first, then whitespace, then the general category.
    pub fn classify(&self, c: char) -> CharClass {
        use GeneralCategory as G;
        if self.standalone.contains(&c) {
            return CharClass::Standalone;
        }
        if self.extra_word.contains(&c) {
            return CharClass::Word;
        }
        if c.is_whitespace() {
            return CharClass::Separator;
        }
        match get_general_category(c) {
            G::UppercaseLetter
            | G::LowercaseLetter
            | G::TitlecaseLetter
            | G::ModifierLetter
            | G::OtherLetter
            | G::DecimalNumber
            | G::LetterNumber
            | G::OtherNumber
            | G::NonspacingMark
            | G::SpacingMark
            | G::EnclosingMark
            | G::PrivateUse => CharClass::Word,
            G::Format | G::Control => CharClass::Strip,
            _ => CharClass::Separator,
        }
    }

    pub fn is_join_hyphen(&self, c: char) -> bool {
        self.join_hyphens.contains(&c)
    }
}

/// Which token sequence a text piece belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// The source and the normalized sequence.
    Both,
    /// The source sequence only: the form of a place that diplomatic search
    /// finds while another form of the place stands for it in the normalized
    /// sequence.
    SourceOnly,
    /// The normalized sequence only: a form diplomatic search does not find.
    NormalizedOnly,
}

/// The two token sequences of a segment reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sequence {
    Source,
    Normalized,
}

impl Target {
    /// Whether `sequence` reads a piece with this target.
    pub fn reads(self, sequence: Sequence) -> bool {
        matches!(
            (self, sequence),
            (Target::Both, _) | (Target::SourceOnly, Sequence::Source) | (Target::NormalizedOnly, Sequence::Normalized)
        )
    }
}

/// One piece of the linear input the tokenizer reads.
#[derive(Debug, Clone, Copy)]
pub enum Flat<'a> {
    /// A slice of a node's `text_value`; `char_offset` is the scalar offset
    /// of the slice's first char in that node.
    Text {
        node: NodeId,
        /// The node's `doc_order`.
        doc_order: i64,
        text: &'a str,
        char_offset: u32,
        ancestor_set_id: u32,
        target: Target,
    },
    /// An attribute value standing for source text. Every token made from it
    /// carries `spans`, the source text it stands for. `target` is the
    /// sequence it enters: the normalized one for a value that gives the
    /// normalized form of the content.
    Value { text: &'a str, spans: &'a [Span], target: Target },
    /// Ends the token in progress in each sequence `target` names.
    Break { target: Target },
}

/// The part of the token in progress that lies in one text piece.
struct Fragment {
    node: NodeId,
    doc_order: i64,
    set: u32,
    start: u32,
    /// Exclusive end of the last kept char.
    end: u32,
}

#[derive(Default)]
struct Builder {
    case_form: String,
    spans: Vec<Span>,
    frag: Option<Fragment>,
    /// The current `Flat::Value` piece's spans are on the token in progress.
    attached: bool,
}

impl Builder {
    fn close_fragment(&mut self) {
        if let Some(f) = self.frag.take() {
            match self.spans.last_mut() {
                Some(last) if last.text_node_id == f.node && last.char_end == f.start => {
                    last.char_end = f.end;
                }
                _ => self.spans.push(Span {
                    text_node_id: f.node,
                    doc_order: f.doc_order,
                    char_start: f.start,
                    char_end: f.end,
                    ancestor_set_id: f.set,
                }),
            }
        }
    }

    fn push(&mut self, c: char, node: NodeId, doc_order: i64, set: u32, idx: u32) {
        self.case_form.push(c);
        match &mut self.frag {
            Some(f) => f.end = idx + 1,
            None => self.frag = Some(Fragment { node, doc_order, set, start: idx, end: idx + 1 }),
        }
    }

    /// Pushes a char of a value piece; the token gets the piece's spans once.
    fn push_value(&mut self, c: char, spans: &[Span]) {
        self.close_fragment();
        self.case_form.push(c);
        if !self.attached {
            self.attached = true;
            self.spans.extend_from_slice(spans);
        }
    }

    fn finish(&mut self, out: &mut Vec<Token>, subs: &Substitutions) {
        self.close_fragment();
        self.attached = false;
        let case_form = std::mem::take(&mut self.case_form);
        let spans = std::mem::take(&mut self.spans);
        if case_form.is_empty() {
            return;
        }
        let diplomatic = diplomatic(&case_form);
        // Every token has a term in each form; one whose normalized form is
        // empty is searched by its diplomatic form.
        let mut normalized = normalized(&case_form, subs);
        if normalized.is_empty() {
            normalized.clone_from(&diplomatic);
        }
        out.push(Token { case_form, diplomatic, normalized, spans });
    }
}

/// Tokenizes the pieces of the source sequence (`Both` and `SourceOnly`
/// text) in order. A token may span several text nodes (one span per
/// fragment). Strip chars stay inside a token's span but not in its forms.
/// Separators and breaks end a token; a standalone char is a token.
pub fn tokenize(classes: &CharClasses, input: &[Flat<'_>], substitutions: &Substitutions) -> Vec<Token> {
    tokenize_form(classes, input, substitutions, Sequence::Source)
}

/// [`tokenize`] for the normalized sequence: `Both` and `NormalizedOnly`
/// text and the `Value` pieces. A token's `case_form` is then the characters
/// of the normalized sequence, the form a value place's
/// attribute gives.
pub fn tokenize_normalized(classes: &CharClasses, input: &[Flat<'_>], substitutions: &Substitutions) -> Vec<Token> {
    tokenize_form(classes, input, substitutions, Sequence::Normalized)
}

fn tokenize_form(
    classes: &CharClasses,
    input: &[Flat<'_>],
    substitutions: &Substitutions,
    form: Sequence,
) -> Vec<Token> {
    let mut out = Vec::new();
    let mut b = Builder::default();
    for piece in input {
        match *piece {
            Flat::Break { target } => {
                if target.reads(form) {
                    b.finish(&mut out, substitutions);
                }
            }
            Flat::Text { node, doc_order, text, char_offset, ancestor_set_id, target } => {
                if !target.reads(form) {
                    continue;
                }
                b.close_fragment();
                for (i, c) in text.chars().enumerate() {
                    let idx = char_offset + i as u32;
                    match classes.classify(c) {
                        CharClass::Word => b.push(c, node, doc_order, ancestor_set_id, idx),
                        CharClass::Strip => {}
                        CharClass::Separator => b.finish(&mut out, substitutions),
                        CharClass::Standalone => {
                            b.finish(&mut out, substitutions);
                            b.push(c, node, doc_order, ancestor_set_id, idx);
                            b.finish(&mut out, substitutions);
                        }
                    }
                }
            }
            Flat::Value { text, spans, target } => {
                if !target.reads(form) {
                    continue;
                }
                b.close_fragment();
                b.attached = false;
                for c in text.chars() {
                    match classes.classify(c) {
                        CharClass::Word => b.push_value(c, spans),
                        CharClass::Strip => {}
                        CharClass::Separator => b.finish(&mut out, substitutions),
                        CharClass::Standalone => {
                            b.finish(&mut out, substitutions);
                            b.push_value(c, spans);
                            b.finish(&mut out, substitutions);
                        }
                    }
                }
            }
        }
    }
    b.finish(&mut out, substitutions);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(join: &[&str]) -> CharClasses {
        CharClasses::new(&Chars {
            join_hyphens: join.iter().map(|s| s.to_string()).collect(),
            extra_word_chars: Vec::new(),
            standalone_chars: Vec::new(),
        })
    }

    fn text(s: &str) -> Vec<Flat<'_>> {
        vec![Flat::Text {
            node: NodeId(1),
            doc_order: 1,
            text: s,
            char_offset: 0,
            ancestor_set_id: 7,
            target: Target::Both,
        }]
    }

    fn toks(c: &CharClasses, s: &str) -> Vec<Token> {
        tokenize(c, &text(s), &Substitutions::default())
    }

    fn forms(t: &[Token]) -> Vec<&str> {
        t.iter().map(|t| t.case_form.as_str()).collect()
    }

    #[test]
    fn a_token_of_only_combining_marks_is_normalized_to_its_diplomatic_form() {
        let t = toks(&profile(&[]), "a \u{301} b");
        assert_eq!(forms(&t), ["a", "\u{301}", "b"]);
        assert_eq!(t[1].diplomatic, "\u{301}");
        assert_eq!(t[1].normalized, "\u{301}");
    }

    #[test]
    fn a_substitution_deleting_a_whole_token_leaves_its_diplomatic_form() {
        let subs =
            Substitutions::new(&[crate::ir::search_profile::Substitution { from: "Et".into(), to: String::new() }]);
        let t = tokenize(&profile(&[]), &text("x et y"), &subs);
        assert_eq!(forms(&t), ["x", "et", "y"]);
        assert_eq!(t[1].normalized, "et");
        assert_eq!(t[0].normalized, "x");
    }

    #[test]
    fn nfc_and_nfd_agree_and_spans_count_scalars() {
        let c = profile(&[]);
        let a = toks(&c, "prin\u{e7}ipio");
        let b = toks(&c, "princ\u{327}ipio");
        assert_eq!(a[0].diplomatic, b[0].diplomatic);
        assert_eq!(a[0].normalized, b[0].normalized);
        assert_eq!(a[0].spans[0].char_end, 9);
        assert_eq!(b[0].spans[0].char_end, 10);
    }

    #[test]
    fn soft_hyphen_is_stripped_and_tab_separates() {
        let c = profile(&[]);
        let t = toks(&c, "was\u{AD}ser");
        assert_eq!(forms(&t), ["wasser"]);
        assert_eq!((t[0].spans[0].char_start, t[0].spans[0].char_end), (0, 7));
        assert_eq!(forms(&toks(&c, "a\tb")), ["a", "b"]);
    }

    #[test]
    fn token_spans_two_nodes_and_break_ends_it() {
        let c = profile(&["-"]);
        let input = [
            Flat::Text {
                node: NodeId(1),
                doc_order: 1,
                text: "ab",
                char_offset: 3,
                ancestor_set_id: 1,
                target: Target::Both,
            },
            Flat::Text {
                node: NodeId(2),
                doc_order: 2,
                text: "cd",
                char_offset: 0,
                ancestor_set_id: 2,
                target: Target::Both,
            },
            Flat::Break { target: Target::Both },
            Flat::Text {
                node: NodeId(2),
                doc_order: 2,
                text: "ef",
                char_offset: 2,
                ancestor_set_id: 2,
                target: Target::Both,
            },
        ];
        let t = tokenize(&c, &input, &Substitutions::default());
        assert_eq!(forms(&t), ["abcd", "ef"]);
        assert_eq!(
            t[0].spans,
            [
                Span {
                    text_node_id: NodeId(1),
                    doc_order: 1,
                    char_start: 3,
                    char_end: 5,
                    ancestor_set_id: 1
                },
                Span {
                    text_node_id: NodeId(2),
                    doc_order: 2,
                    char_start: 0,
                    char_end: 2,
                    ancestor_set_id: 2
                },
            ]
        );
        assert!(c.is_join_hyphen('-'));
    }
}
