//! Font families whose woff2 files are compiled into the binary.
//!
//! A bundled family is served from `{prefix}/fonts/{file}` by the host
//! server, where `prefix` is that server's URL prefix. File names carry
//! the first 8 hex characters of the SHA-256 of their content, so a
//! changed face or stylesheet gets a new URL and may be cached forever.
//! The stylesheet embeds the prefix, so its text (and name) is computed
//! per prefix.
//!
//! Every face's file sits in `resources/fonts/` with a README row (its
//! SHA-256, source, version and licence) and the licence text it names:
//! the SIL Open Font License 1.1 without a Reserved Font Name, so the
//! woff2 conversion may keep the family name. `tests/bundled_fonts_digests.rs`
//! checks the rows, the digests and the licence texts.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write;
use std::sync::LazyLock;

use sha2::{Digest, Sha256};

struct Face {
    stem: &'static str,
    weight: u16,
    italic: bool,
    bytes: &'static [u8],
}

struct Family {
    name: &'static str,
    slug: &'static str,
    faces: &'static [Face],
}

macro_rules! face {
    ($stem:literal, $weight:literal, $italic:literal) => {
        Face {
            stem: $stem,
            weight: $weight,
            italic: $italic,
            bytes: include_bytes!(concat!("../../resources/fonts/", $stem, ".woff2")),
        }
    };
}

static FAMILIES: &[Family] = &[
    Family {
        name: "Jost",
        slug: "jost",
        faces: &[
            face!("jost-regular", 400, false),
            face!("jost-italic", 400, true),
            face!("jost-medium", 500, false),
            face!("jost-medium-italic", 500, true),
        ],
    },
    Family {
        name: "Junicode",
        slug: "junicode",
        faces: &[
            face!("junicode-regular", 400, false),
            face!("junicode-bold", 700, false),
            face!("junicode-italic", 400, true),
            face!("junicode-bold-italic", 700, true),
        ],
    },
    Family {
        name: "Roboto Mono",
        slug: "roboto-mono",
        faces: &[face!("roboto-mono-regular", 400, false)],
    },
];

const CSS_CONTENT_TYPE: &str = "text/css; charset=utf-8";
const WOFF2_CONTENT_TYPE: &str = "font/woff2";

/// `Cache-Control` for every bundled asset: names carry a content hash.
pub const CACHE_CONTROL: &str = "public, max-age=31536000, immutable";

/// URL file name of each face by stem; independent of the prefix.
static FACE_FILE_NAMES: LazyLock<HashMap<&'static str, String>> = LazyLock::new(|| {
    FAMILIES
        .iter()
        .flat_map(|f| f.faces)
        .map(|face| (face.stem, format!("{}.{}.woff2", face.stem, hash8(face.bytes))))
        .collect()
});

fn hash8(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))[..8].to_string()
}

fn family(name: &str) -> Option<&'static Family> {
    FAMILIES.iter().find(|f| f.name.eq_ignore_ascii_case(name))
}

fn face_file_name(face: &Face) -> &'static str {
    &FACE_FILE_NAMES[face.stem]
}

fn stylesheet_text(family: &Family, prefix: &str) -> String {
    let mut css = String::new();
    for face in family.faces {
        let style = if face.italic { "italic" } else { "normal" };
        writeln!(
            css,
            "@font-face {{ font-family: \"{}\"; font-weight: {}; font-style: {style}; \
             font-display: swap; src: url(\"{prefix}/fonts/{}\") format(\"woff2\"); }}",
            family.name,
            face.weight,
            face_file_name(face),
        )
        .expect("writing to a String cannot fail");
    }
    css
}

fn stylesheet_file_name(family: &Family, prefix: &str) -> String {
    format!("{}.{}.css", family.slug, hash8(stylesheet_text(family, prefix).as_bytes()))
}

/// Bundled family names in their catalog casing.
pub fn names() -> impl Iterator<Item = &'static str> {
    FAMILIES.iter().map(|f| f.name)
}

/// The catalog casing of a bundled family name; `None` for any other name.
pub fn canonical_name(name: &str) -> Option<&'static str> {
    family(name).map(|f| f.name)
}

/// URL of the stylesheet for a bundled family under `prefix`.
pub fn stylesheet_href(name: &str, prefix: &str) -> Option<String> {
    let family = family(name)?;
    Some(format!("{prefix}/fonts/{}", stylesheet_file_name(family, prefix)))
}

/// Content type and bytes of the bundled asset called `file_name`, as
/// linked under `prefix`. `None` for any name not currently produced.
pub fn asset(file_name: &str, prefix: &str) -> Option<(&'static str, Cow<'static, [u8]>)> {
    for family in FAMILIES {
        if stylesheet_file_name(family, prefix) == file_name {
            return Some((CSS_CONTENT_TYPE, Cow::Owned(stylesheet_text(family, prefix).into_bytes())));
        }
        for face in family.faces {
            if face_file_name(face) == file_name {
                return Some((WOFF2_CONTENT_TYPE, Cow::Borrowed(face.bytes)));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_of(url: &str) -> &str {
        url.rsplit('/').next().unwrap()
    }

    #[test]
    fn stylesheet_has_one_font_face_per_face_under_the_prefix() {
        for prefix in ["", "/edition/base"] {
            let junicode = stylesheet_text(family("Junicode").unwrap(), prefix);
            assert_eq!(junicode.matches("font-display: swap;").count(), 4);
            for (weight, style) in [(400, "normal"), (700, "normal"), (400, "italic"), (700, "italic")] {
                let face = format!("font-family: \"Junicode\"; font-weight: {weight}; font-style: {style};");
                assert_eq!(junicode.matches(&face).count(), 1, "{face}");
            }
            assert_eq!(junicode.matches(&format!("url(\"{prefix}/fonts/junicode-")).count(), 4);
        }
    }

    #[test]
    fn face_file_name_carries_the_first_8_hex_chars_of_the_sha256() {
        let face = &family("Roboto Mono").unwrap().faces[0];
        let digest = format!("{:x}", Sha256::digest(face.bytes));
        assert_eq!(face_file_name(face), format!("roboto-mono-regular.{}.woff2", &digest[..8]));
    }

    #[test]
    fn asset_answers_every_link_the_stylesheet_produces() {
        for prefix in ["", "/edition/base"] {
            for name in names() {
                let href = stylesheet_href(name, prefix).unwrap();
                assert!(href.starts_with(&format!("{prefix}/fonts/")));
                let (content_type, css) = asset(file_of(&href), prefix).unwrap();
                assert_eq!(content_type, "text/css; charset=utf-8");
                let css = String::from_utf8(css.into_owned()).unwrap();
                let mut srcs = 0;
                for part in css.split("url(\"").skip(1) {
                    let src = part.split('"').next().unwrap();
                    assert!(src.starts_with(&format!("{prefix}/fonts/")));
                    let (content_type, bytes) = asset(file_of(src), prefix).unwrap();
                    assert_eq!(content_type, "font/woff2");
                    assert!(!bytes.is_empty());
                    srcs += 1;
                }
                assert_eq!(srcs, family(name).unwrap().faces.len());
            }
        }
    }

    #[test]
    fn asset_refuses_outdated_unknown_hostile_and_cdn_only_names() {
        let href = stylesheet_href("Junicode", "").unwrap();
        let file = file_of(&href);
        let face = face_file_name(&family("Junicode").unwrap().faces[0]);
        for name in [
            "",
            "junicode.00000000.css",
            "junicode-bold.00000000.woff2",
            "junicode-regular.woff2",
            "unknown.12345678.css",
            "eb-garamond.12345678.css",
            &format!("../{face}"),
        ] {
            assert!(asset(name, "").is_none(), "{name}");
        }
        // A stylesheet built for another prefix is outdated under this one.
        assert!(asset(file, "/edition/base").is_none());
    }

    #[test]
    fn stylesheet_href_is_case_insensitive_on_the_family_name() {
        assert_eq!(stylesheet_href("roboto mono", "/p"), stylesheet_href("Roboto Mono", "/p"));
        assert!(stylesheet_href("roboto mono", "/p").is_some());
    }
}
