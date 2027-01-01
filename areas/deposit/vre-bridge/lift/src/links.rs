use std::borrow::Cow;
use std::collections::HashSet;

use oxigraph::model::Term;
use quick_xml::Reader;
use quick_xml::errors::IllFormedError;
use quick_xml::escape::unescape;
use quick_xml::events::{BytesStart, Event};

use crate::model::kb;
use crate::selection::Selection;
use crate::snapshot::index::Index;
use crate::snapshot::kinds;

#[derive(Debug, Default)]
pub(crate) struct LeftOutTargets(HashSet<String>);

impl LeftOutTargets {
    pub(crate) fn of(index: &Index, selection: &Selection) -> LeftOutTargets {
        let mut iris = HashSet::new();
        for iri in selection.left_out() {
            iris.insert(iri.to_owned());
            if let (Some((resource, _)), Some(value)) = (iri.split_once("/values/"), index.get(iri)) {
                iris.extend(kinds::objects(value, kb::VALUE_HAS_UUID).into_iter().filter_map(|o| match o {
                    Term::Literal(uuid) => Some(format!("{resource}/values/{}", uuid.value())),
                    _ => None,
                }));
            }
        }
        LeftOutTargets(iris)
    }

    pub(crate) fn has(&self, link: &str) -> bool {
        let iri = match link.split_once("ark:/") {
            Some((base, ark)) if !base.trim_start().contains(char::is_whitespace) => iri_of_ark(ark).map(Cow::Owned),
            _ => Some(Cow::Borrowed(link.trim())),
        };
        iri.is_some_and(|iri| {
            let resource = iri.split_once("/values/").map_or(&*iri, |(resource, _)| resource);
            self.0.contains(resource) || self.0.contains(&*iri)
        })
    }

    pub(crate) fn unlink<'x>(&self, xml: &'x str) -> Cow<'x, str> {
        if self.0.is_empty() {
            return Cow::Borrowed(xml);
        }
        match self.rewrite(xml) {
            Ok(Some(rewritten)) => Cow::Owned(rewritten),
            Ok(None) | Err(_) => Cow::Borrowed(xml),
        }
    }

    fn rewrite(&self, xml: &str) -> Result<Option<String>, quick_xml::Error> {
        let body = xml.trim_start_matches('\u{FEFF}');
        let mut out = xml[..xml.len() - body.len()].to_owned();
        let mut changed = false;
        let mut open = Vec::new();
        let mut reader = Reader::from_str(body);
        loop {
            let start = reader.buffer_position() as usize;
            let event = reader.read_event()?;
            let raw = &body[start..reader.buffer_position() as usize];
            let kept = match event {
                Event::Eof => break,
                Event::Start(tag) => {
                    let kept = self.tag(&tag, raw, ">")?;
                    open.push(kept.is_empty());
                    kept
                }
                Event::Empty(tag) => self.tag(&tag, raw, "/>")?,
                Event::End(_) if open.pop() == Some(true) => Cow::Borrowed(""),
                _ => Cow::Borrowed(raw),
            };
            changed |= kept != raw;
            out.push_str(&kept);
        }
        if !open.is_empty() {
            return Err(IllFormedError::MissingEndTag(String::new()).into());
        }
        Ok(changed.then_some(out))
    }

    fn tag<'r>(&self, tag: &BytesStart<'_>, raw: &'r str, close: &str) -> Result<Cow<'r, str>, quick_xml::Error> {
        let mut kept = format!("<{}", String::from_utf8_lossy(tag.name().as_ref()));
        let mut changed = false;
        for attribute in tag.attributes() {
            let attribute = attribute?;
            let value = String::from_utf8_lossy(&attribute.value);
            if self.has(&unescape(&value).unwrap_or(Cow::Borrowed(&*value))) {
                if tag.local_name().as_ref() == b"a" && attribute.key.local_name().as_ref() == b"href" {
                    return Ok(Cow::Borrowed(""));
                }
                changed = true;
                continue;
            }
            let quote = if value.contains('"') { '\'' } else { '"' };
            let key = String::from_utf8_lossy(attribute.key.as_ref());
            kept.push_str(&format!(" {key}={quote}{value}{quote}"));
        }
        kept.push_str(close);
        Ok(if changed { Cow::Owned(kept) } else { Cow::Borrowed(raw) })
    }
}

fn iri_of_ark(ark: &str) -> Option<String> {
    let path = ark.split_once('.').map_or(ark, |(path, _)| path);
    let mut segments = path.trim().split('/').skip(2);
    let shortcode = segments.next()?.to_ascii_uppercase();
    let mut ids = segments.map(|id| {
        let mut id = id.replace('=', "-");
        id.pop();
        id
    });
    let resource = format!("http://rdfh.ch/{shortcode}/{}", ids.next()?);
    Some(match ids.next() {
        Some(value) => format!("{resource}/values/{value}"),
        None => resource,
    })
}
