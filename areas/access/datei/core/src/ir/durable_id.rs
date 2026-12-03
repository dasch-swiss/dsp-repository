//! Durable identity for an element node — the one place an id is built.
//!
//! A `durable_id` survives a reload, so a URL copied out of the
//! presenter keeps resolving after the source XML is reloaded and the
//! view reconfigured. It is **stored** on `nodes.durable_id`, computed
//! once inside the load transaction, and read verbatim thereafter:
//! consumers never derive or reconstruct one. The one parse is the
//! configuration converter, which splits a chunk's id at `~` to
//! re-token it. See the README "The URL surface" for how `?at=`
//! resolves against it.
//!
//! ```text
//! durable_id := file-token "~" body
//! file-token := sha256(source_files.original_path) as hex, first 12
//! body       := @xml:id          -- when the edition named it
//!             | element-ordinal  -- otherwise (a bare number)
//! ```
//!
//! Two properties make the shape work, both measured on the full Keller
//! corpus (4506 files, 4.4M elements):
//!
//! - **`~` can appear in neither part.** XML NCName forbids it, so an `@xml:id` cannot contain one
//!   (0 occurrences in 3,273,182 corpus ids), and the token is hex (`0-9a-f`). It is also URL-safe
//!   unescaped (unreserved, RFC 3986).
//! - **The token depends only on its own file's path**, so adding or removing *other* files cannot
//!   repoint an existing id.
//!
//! The two body kinds cannot collide: **NCName forbids a leading digit**,
//! so a body starting `0-9` is always ours and any other body is always
//! the edition's.

use sha2::{Digest, Sha256};

/// Width of the file token, in hex characters.
///
/// Fixed: widening it changes **every** id for **every** file.
const FILE_TOKEN_HEX_CHARS: usize = 12;

/// Separates the two parts. Private: no consumer parses an id — they
/// read the column and compare it whole.
const SEPARATOR: char = '~';

/// Where an id's body comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdBody<'a> {
    /// The edition's own `@xml:id`, unsuffixed.
    ///
    /// Pass this only for an id that is unique within its file. A
    /// collided one (`nodes.xml_id_collision != 0`) is not a usable
    /// anchor — the edition has not in fact uniquely named the thing —
    /// so the caller uses [`IdBody::Ordinal`] instead.
    XmlId(&'a str),
    /// Our own numbering: the node's position among the **element**
    /// nodes of its file, 1-based. Rendered as a bare number, which
    /// NCName's no-leading-digit rule keeps disjoint from any `@xml:id`.
    ///
    /// Counted over element nodes only, so reformatting the XML cannot
    /// renumber it.
    Ordinal(u64),
}

/// The file component of every id in one file.
///
/// Derived from `source_files.original_path`, so a rename changes it —
/// accepted, and out of scope for a published edition.
pub fn file_token(original_path: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(original_path.as_bytes());
    let hex = format!("{:x}", hasher.finalize());
    hex[..FILE_TOKEN_HEX_CHARS].to_string()
}

/// Build a `durable_id`. The only id constructor in the tree.
pub fn build(file_token: &str, body: IdBody<'_>) -> String {
    match body {
        IdBody::XmlId(id) => format!("{file_token}{SEPARATOR}{id}"),
        IdBody::Ordinal(n) => format!("{file_token}{SEPARATOR}{n}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_is_twelve_hex_chars() {
        let t = file_token("Briefe/BNR0001_x.xml");
        assert_eq!(t.len(), FILE_TOKEN_HEX_CHARS);
        assert!(
            t.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
            "token must be lowercase hex so it can never contain the separator: {t}"
        );
    }

    #[test]
    fn token_depends_only_on_its_own_path() {
        // The property a sorted rank would lack: what other files exist
        // is irrelevant.
        let a = file_token("Briefe/BNR0002_x.xml");
        assert_eq!(a, file_token("Briefe/BNR0002_x.xml"));
        assert_ne!(a, file_token("Briefe/BNR0001_x.xml"));
    }

    #[test]
    fn xml_id_body_uses_the_editions_own_name() {
        assert_eq!(build("b2d96e1fc0f2", IdBody::XmlId("KELLER.G")), "b2d96e1fc0f2~KELLER.G");
    }

    /// Real corpus ids contain dots (`comment.doku.34.808.009.03.NR0001`),
    /// which is why `.` cannot also separate the key's parts.
    #[test]
    fn a_dotted_xml_id_survives_verbatim() {
        assert_eq!(
            build("b2d96e1fc0f2", IdBody::XmlId("comment.doku.34.808.009.03.NR0001")),
            "b2d96e1fc0f2~comment.doku.34.808.009.03.NR0001"
        );
    }

    #[test]
    fn ordinal_body_is_a_bare_number() {
        assert_eq!(build("b2d96e1fc0f2", IdBody::Ordinal(1842)), "b2d96e1fc0f2~1842");
    }

    /// The two body spaces are disjoint by NCName's no-leading-digit
    /// rule. Verified against the corpus: 0 of 3,273,182 real ids start
    /// with a digit.
    #[test]
    fn the_two_body_kinds_cannot_collide() {
        let t = "b2d96e1fc0f2";
        // `e1` is a real corpus @xml:id (a <witness>), and it sits at
        // element-ordinal 34 in one file. Both must be addressable.
        let as_xml_id = build(t, IdBody::XmlId("e1"));
        let as_ordinal = build(t, IdBody::Ordinal(34));
        assert_ne!(as_xml_id, as_ordinal);

        // And an ordinal never parses as an NCName.
        let ordinal_id = build(t, IdBody::Ordinal(1));
        let (_, ordinal_body) = ordinal_id.split_once(SEPARATOR).unwrap();
        assert!(
            ordinal_body.starts_with(|c: char| c.is_ascii_digit()),
            "an ordinal body must start with a digit, which NCName forbids"
        );
        let (_, xml_body) = as_xml_id.split_once(SEPARATOR).unwrap();
        assert!(!xml_body.starts_with(|c: char| c.is_ascii_digit()));
    }

    /// Splitting on the first separator recovers both parts. This is the
    /// whole of "parsing" an id, and it happens only at the URL boundary.
    #[test]
    fn the_first_separator_splits_token_from_body() {
        for body in [
            IdBody::XmlId("KELLER.G"),
            IdBody::XmlId("comment.doku.34.808.009.03.NR0001"),
            IdBody::Ordinal(7),
        ] {
            let id = build("b2d96e1fc0f2", body);
            let (token, rest) = id.split_once(SEPARATOR).expect("one separator");
            assert_eq!(token, "b2d96e1fc0f2");
            assert!(!rest.is_empty());
        }
    }

    /// NCName forbids `~`, so a well-formed input can never introduce a
    /// second separator. Asserted rather than commented because the
    /// single-split parse depends on it.
    #[test]
    fn no_separator_leaks_into_the_body_for_ncname_input() {
        let id = build("b2d96e1fc0f2", IdBody::XmlId("a-b_c.1"));
        assert_eq!(id.matches(SEPARATOR).count(), 1);
    }

    #[test]
    fn distinct_bodies_give_distinct_ids() {
        let t = "b2d96e1fc0f2";
        let ids = [
            build(t, IdBody::XmlId("KELLER.G")),
            build(t, IdBody::XmlId("KELLER.E")),
            build(t, IdBody::Ordinal(1)),
            build(t, IdBody::Ordinal(2)),
        ];
        let unique: std::collections::HashSet<_> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len(), "build must be injective: {ids:?}");
    }
}
