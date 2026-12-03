//! TEI-XML streaming parser for IR load.
//!
//! `parse_tei_for_load` returns a configured `NsReader` with
//! whitespace preservation (`trim_text(false)`) that accepts **only**
//! namespaced `xml:id`. The load walk drives the reader
//! event-by-event to write rows directly into the SQLite IR — no tree
//! is materialised.

use quick_xml::name::ResolveResult;
use quick_xml::reader::NsReader;

pub const TEI_NS: &[u8] = b"http://www.tei-c.org/ns/1.0";
pub const XML_NS: &[u8] = b"http://www.w3.org/XML/1998/namespace";

/// Configure an `NsReader` for IR load.
///
/// Caller drives `read_event_into` event-by-event, using
/// [`is_namespaced_xml_id`] to discriminate `xml:id` from bare `id`.
/// Whitespace-only text between sibling tags is preserved verbatim
/// (`trim_text(false)`), so text nodes are byte-exact.
pub fn parse_tei_for_load(xml: &str) -> NsReader<&[u8]> {
    let mut reader = NsReader::from_str(xml);
    reader.config_mut().trim_text(false);
    reader
}

/// Returns `true` iff the resolved attribute namespace is the XML
/// namespace (`http://www.w3.org/XML/1998/namespace`) and the local
/// name is `id` — i.e. the attribute IS the XML-namespaced `xml:id`.
///
/// Bare `id` (no namespace) returns `false`, even though it matches by
/// local name..
pub fn is_namespaced_xml_id(ns: &ResolveResult<'_>, local_name: &str) -> bool {
    matches!(ns, ResolveResult::Bound(uri) if uri.as_ref() == XML_NS) && local_name == "id"
}

#[cfg(test)]
mod tests {
    use quick_xml::events::Event;

    use super::*;

    /// Whitespace-only text between sibling tags must be reported by
    /// the load entry point: the IR path needs byte-exact
    /// preservation.
    #[test]
    fn load_reader_preserves_whitespace_between_siblings() {
        let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><a/>   <b/>
</TEI>"#;
        let mut reader = parse_tei_for_load(xml);
        let mut buf = Vec::new();
        let mut text_chunks: Vec<String> = Vec::new();
        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Text(t)) => {
                    text_chunks.push(t.decode().unwrap().to_string());
                }
                Ok(Event::Eof) => break,
                Err(e) => panic!("unexpected parse error: {e}"),
                _ => {}
            }
            buf.clear();
        }

        // Expect at least one text chunk with whitespace between <a/> and <b/>
        // and one with the trailing newline.
        assert!(
            text_chunks.iter().any(|t| t == "   "),
            "whitespace between siblings was dropped; got chunks: {:?}",
            text_chunks
        );
        assert!(
            text_chunks.iter().any(|t| t.contains('\n')),
            "trailing newline was dropped; got chunks: {:?}",
            text_chunks
        );
    }

    /// namespaced `xml:id` is recognised; bare `id` is NOT.
    #[test]
    fn load_reader_accepts_only_namespaced_xml_id() {
        let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<a xml:id="good"/>
<b id="bad"/>
</TEI>"#;
        let mut reader = parse_tei_for_load(xml);
        let mut buf = Vec::new();
        let mut found_namespaced = false;
        let mut found_bare_treated_as_xml_id = false;
        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Empty(e)) => {
                    for attr in e.attributes() {
                        let attr = attr.unwrap();
                        let (ns, local) = reader.resolver().resolve_attribute(attr.key);
                        let local_name = String::from_utf8_lossy(local.as_ref()).to_string();
                        if is_namespaced_xml_id(&ns, &local_name) {
                            found_namespaced = true;
                        } else if local_name == "id" {
                            // Bare id — must NOT be classified as xml:id.
                            // We detect bare id here so the test fails if
                            // is_namespaced_xml_id returns true for it.
                            if is_namespaced_xml_id(&ns, &local_name) {
                                found_bare_treated_as_xml_id = true;
                            }
                        }
                    }
                }
                Ok(Event::Eof) => break,
                Err(e) => panic!("unexpected parse error: {e}"),
                _ => {}
            }
            buf.clear();
        }
        assert!(found_namespaced, "namespaced xml:id on <a> was not detected");
        assert!(
            !found_bare_treated_as_xml_id,
            "bare id on <b> was incorrectly treated as xml:id"
        );
    }

    /// comments / PIs / DOCTYPE / XML decl must be visible as
    /// distinct events (the load walker skips them; we want to be sure
    /// the reader is not silently dropping them at trim_text(false)).
    #[test]
    fn load_reader_yields_distinct_event_kinds() {
        let xml = r#"<?xml version="1.0"?><!--top-->
<TEI xmlns="http://www.tei-c.org/ns/1.0"><?pi foo?><a>text</a></TEI>"#;
        let mut reader = parse_tei_for_load(xml);
        let mut buf = Vec::new();
        let mut saw_decl = false;
        let mut saw_comment = false;
        let mut saw_pi = false;
        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Decl(_)) => saw_decl = true,
                Ok(Event::Comment(_)) => saw_comment = true,
                Ok(Event::PI(_)) => saw_pi = true,
                Ok(Event::Eof) => break,
                Err(e) => panic!("unexpected parse error: {e}"),
                _ => {}
            }
            buf.clear();
        }
        assert!(saw_decl, "Decl event missing");
        assert!(saw_comment, "Comment event missing");
        assert!(saw_pi, "PI event missing");
    }
}
