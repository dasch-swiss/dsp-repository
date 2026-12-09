//! The image table: a CSV file an image map's source names, mapping each
//! key to one image per row. UTF-8 without a byte-order mark, RFC 4180
//! with comma separators, lines ended by CRLF or LF, no blank line, and the header
//! exactly `key,value` or `key,value,label`. A key may have several rows;
//! the same key and value twice is refused, and so is a key or value of
//! only dots.

use std::collections::HashMap;

use super::image_map::{only_dots, ImageMapError, ImageMapErrors, Problem};

/// One row of an image table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableRow {
    /// The line the record starts on, 1-based.
    pub line: usize,
    pub key: String,
    pub value: String,
    pub label: Option<String>,
}

/// Reads the image table `text` of the file `file`, reporting every
/// problem with the line its record starts on.
pub fn parse(file: &str, text: &str) -> Result<Vec<TableRow>, ImageMapErrors> {
    let mut found = Vec::new();
    let mut at = |line: usize, problem: Problem| found.push(ImageMapError { file: file.to_string(), line, problem });
    if text.starts_with('\u{feff}') {
        at(1, Problem::ByteOrderMark);
        return Err(ImageMapErrors(found));
    }

    let mut records = Records { text, pos: 0, line: 1 };
    let Some(header) = records.next() else {
        at(1, Problem::Header(String::new()));
        return Err(ImageMapErrors(found));
    };
    let columns = match header {
        Ok((_, fields)) if fields == ["key", "value"] => 2,
        Ok((_, fields)) if fields == ["key", "value", "label"] => 3,
        Ok((line, fields)) => {
            at(line, Problem::Header(fields.join(",")));
            return Err(ImageMapErrors(found));
        }
        Err((line, problem)) => {
            at(line, problem);
            return Err(ImageMapErrors(found));
        }
    };

    let mut rows = Vec::new();
    let mut seen: HashMap<(String, String), usize> = HashMap::new();
    for record in records {
        let (line, mut fields) = match record {
            Ok(record) => record,
            Err((line, problem)) => {
                at(line, problem);
                continue;
            }
        };
        if fields.is_empty() {
            at(line, Problem::BlankLine);
            continue;
        }
        if fields.len() != columns {
            at(line, Problem::FieldCount { found: fields.len(), expected: columns });
            continue;
        }
        let label = if columns == 3 {
            fields.pop().filter(|l| !l.is_empty())
        } else {
            None
        };
        let value = fields.pop().unwrap_or_default();
        let key = fields.pop().unwrap_or_default();
        if key.is_empty() {
            at(line, Problem::EmptyField("key"));
            continue;
        }
        if value.is_empty() {
            at(line, Problem::EmptyField("value"));
            continue;
        }
        if let Some((field, text)) = [("key", &key), ("value", &value)].into_iter().find(|(_, t)| only_dots(t)) {
            at(line, Problem::OnlyDots(field, text.clone()));
            continue;
        }
        if let Some(&first_line) = seen.get(&(key.clone(), value.clone())) {
            at(line, Problem::DuplicateRow { key, value, first_line });
            continue;
        }
        seen.insert((key.clone(), value.clone()), line);
        rows.push(TableRow { line, key, value, label });
    }
    if found.is_empty() {
        Ok(rows)
    } else {
        Err(ImageMapErrors(found))
    }
}

/// The records of a CSV text, each with the line it starts on. A record
/// with a problem is skipped to the end of its line, or, when a quoted
/// field is not closed, to the end of the text.
struct Records<'a> {
    text: &'a str,
    pos: usize,
    line: usize,
}

type Record = Result<(usize, Vec<String>), (usize, Problem)>;

impl Iterator for Records<'_> {
    type Item = Record;

    fn next(&mut self) -> Option<Record> {
        if self.pos >= self.text.len() {
            return None;
        }
        let start = self.line;
        for blank in ["\n", "\r\n"] {
            if self.text[self.pos..].starts_with(blank) {
                self.pos += blank.len();
                self.line += 1;
                return Some(Ok((start, Vec::new())));
            }
        }
        let mut fields = Vec::new();
        let mut field = String::new();
        let mut chars = self.text[self.pos..].char_indices().peekable();
        let mut quoted = false;
        let mut in_quotes = false;
        let mut after_quote = false;
        let mut problem = None;
        let mut end = self.text.len() - self.pos;
        while let Some((i, c)) = chars.next() {
            if in_quotes {
                match c {
                    '"' if chars.peek().is_some_and(|(_, n)| *n == '"') => {
                        chars.next();
                        field.push('"');
                    }
                    '"' => {
                        in_quotes = false;
                        after_quote = true;
                    }
                    '\n' => {
                        self.line += 1;
                        field.push(c);
                    }
                    _ => field.push(c),
                }
                continue;
            }
            match c {
                ',' => {
                    fields.push(std::mem::take(&mut field));
                    quoted = false;
                    after_quote = false;
                }
                '\r' if chars.peek().is_some_and(|(_, n)| *n == '\n') => {}
                '\r' => {
                    problem.get_or_insert(Problem::BareCarriageReturn);
                }
                '\n' => {
                    self.line += 1;
                    end = i + 1;
                    break;
                }
                '"' if field.is_empty() && !quoted => {
                    quoted = true;
                    in_quotes = true;
                }
                '"' => {
                    problem.get_or_insert(Problem::StrayQuote);
                }
                _ if after_quote => {
                    problem.get_or_insert(Problem::AfterQuote);
                }
                _ => field.push(c),
            }
        }
        if in_quotes {
            problem = Some(Problem::UnclosedQuote);
        }
        self.pos += end;
        fields.push(field);
        Some(match problem {
            Some(problem) => Err((start, problem)),
            None => Ok((start, fields)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problems(text: &str) -> Vec<(usize, Problem)> {
        parse("t.csv", text)
            .expect_err("the table is refused")
            .0
            .into_iter()
            .map(|e| (e.line, e.problem))
            .collect()
    }

    #[test]
    fn test_parse_reads_quoted_fields_and_labels() {
        let rows = parse("t.csv", "key,value,label\r\ng001r,\"a,b\",\"Recto \"\"1\"\"\"\ng001r,c,\n").unwrap();
        assert_eq!(
            rows,
            vec![
                TableRow {
                    line: 2,
                    key: "g001r".into(),
                    value: "a,b".into(),
                    label: Some("Recto \"1\"".into())
                },
                TableRow { line: 3, key: "g001r".into(), value: "c".into(), label: None },
            ]
        );
    }

    #[test]
    fn test_parse_record_spanning_lines_reports_its_start() {
        let found = problems("key,value\n\"a\nb\",x,y\nc,d\n");
        assert_eq!(found, vec![(2, Problem::FieldCount { found: 3, expected: 2 })]);
    }

    #[test]
    fn test_parse_wrong_header_is_refused() {
        assert_eq!(problems("id,url\na,b\n"), vec![(1, Problem::Header("id,url".into()))]);
    }

    #[test]
    fn test_parse_duplicate_key_and_value_names_both_lines() {
        let found = problems("key,value\na,b\na,c\na,b\n");
        assert_eq!(
            found,
            vec![(4, Problem::DuplicateRow { key: "a".into(), value: "b".into(), first_line: 2 })]
        );
    }

    #[test]
    fn test_parse_malformed_records_are_each_reported() {
        let found = problems("key,value\na\"b,c\n\"a\"b,c\nok,ok\n\"open,x\n");
        assert_eq!(
            found,
            vec![
                (2, Problem::StrayQuote),
                (3, Problem::AfterQuote),
                (5, Problem::UnclosedQuote)
            ]
        );
    }

    #[test]
    fn test_parse_blank_line_is_named() {
        assert_eq!(problems("key,value\na,b\n\nc,d\n"), vec![(3, Problem::BlankLine)]);
    }

    #[test]
    fn test_parse_last_record_without_newline_and_crlf_in_quotes() {
        let rows = parse("t.csv", "key,value\r\n\"ä\r\nb\",c\r\nd,e").unwrap();
        assert_eq!((rows[0].key.as_str(), rows[1].line), ("ä\r\nb", 4));
    }

    #[test]
    fn test_parse_empty_quoted_field_is_no_blank_line() {
        assert_eq!(
            problems("key,value\n\"\"\n"),
            vec![(2, Problem::FieldCount { found: 1, expected: 2 })]
        );
    }

    #[test]
    fn test_parse_key_or_value_of_only_dots_is_refused() {
        assert_eq!(
            problems("key,value\n..,a\nb,.\nc,a.b\n"),
            vec![
                (2, Problem::OnlyDots("key", "..".into())),
                (3, Problem::OnlyDots("value", ".".into()))
            ]
        );
    }

    #[test]
    fn test_parse_byte_order_mark_is_refused() {
        assert_eq!(problems("\u{feff}key,value\n"), vec![(1, Problem::ByteOrderMark)]);
    }
}
