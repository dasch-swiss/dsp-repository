# Images

An edition's images are IIIF images on their own hosts. DaTEI never
reads, copies or serves an image's bytes, and authorises no image per
request (ADR-0012): it stores each image's resolved IIIF address, and the
reader's browser fetches the image from its host.

Which elements anchor which images is said by an **image map**, a TOML
file in a format DaTEI defines, and by the **image tables** its sources
name. Both are loaded artefacts, like a driving file and a TOC: deposited
with the edition's files, listed in the file layout under their roles
(`image-map`, `image-table`), and loaded by the Rebuild. Image data never
goes into the loaded nodes or their attributes, and the TEI is never
edited.

The format is DaTEI's own. Editions encode images in many ways, and a
project's script converts its encoding and any export into a map and its
tables; DaTEI reads no other format. A map or table that breaks the
format is refused, with every problem it has.

## The configuration

```toml
[[project.image_maps]]
name = "facsimiles"
path = "images/facsimiles.toml"   # a logical path among the project's files
```

Two maps of one name are refused when the configuration is applied.

## The map

A map has `[[source]]` tables, which say where images live and how a key
becomes an address, and `[[rule]]` tables, which say which elements anchor
an image and how their key is formed.

```toml
[[source]]
name = "emanus"
kind = "iiif_image"
iiif_version = 2
template = "https://www.e-manuscripta.ch/i3f/v20/{key}"
licence = "Public Domain Mark 1.0"
permalink = "https://www.e-manuscripta.ch/zuz/content/pageview/{key}"

[[source]]
name = "ubbe"
kind = "iiif_image"
iiif_version = 3
template = "https://iiif.example.org/image/v3/{value}"
table = "images/parzival.csv"
label = "UB Bern"

[[rule]]
name = "keller-pages"
selector = "tei-pb[data-corresp]"
key = [{ attribute = "corresp", regex = "^emanus:(\\d+)$" }]
source = "emanus"
role = "facsimile"

[[rule]]
name = "parzival-pages"
selector = "tei-pb"
key = [{ xml_id = true }]
source = "ubbe"
role = "facsimile"
```

### Sources

| Key | | |
|---|---|---|
| `name` | required | unique in the map |
| `kind` | required | `iiif_image`, the only kind |
| `iiif_version` | required | `2` or `3`, the IIIF Image API version of the service; it decides the full-image path (`full/full` or `full/max`) without a lookup |
| `template` | required | the image service's URL, without `/info.json` |
| `table` | optional | the logical path of an image table, listed in the layout as `image-table` |
| `label`, `licence` | optional | text shown with the source's images |
| `permalink` | optional | a URL template for the image's citation or permalink |

A template is an `https` URL with placeholders: `{key}`, the key a rule
formed, and, for a source with a table, `{value}`, the value of the
table row for the key. A source without a table uses `{key}`; one with a
table uses `{value}`. Placeholders come after the host, so every URL a
template makes is on the template's host. A template holds no user name or
password, no whitespace or control character, and none of
`` " ' < > \ ^ ` | ``. A key or value is percent-encoded where it fills a
placeholder, `/` included, so it stays one path segment. A key or value
of only dots (`.`, `..`) never fills one, since a URL reads it, encoded or
not, as a step in the path: a table refuses such a cell, and the resolve
reports such a key (see [The report](#the-report)).

### Rules

| Key | | |
|---|---|---|
| `name` | required | unique in the map; a fallback names a rule by it |
| `selector` | required | `tei-{element}`, `tei-{element}[data-{attr}]` or `tei-{element}[data-{attr}="value"]`, any element |
| `key` | required | a list of key parts, concatenated |
| `source` | required | a source of the same map |
| `role` | required | a free label, such as `facsimile` or `photo`, that viewers and printer rules filter on |
| `scope` | optional | `milestone` or `element` |
| `streams` | optional | element names, default `["note", "teiHeader"]` |
| `label` | optional | the label of the images the rule yields; a table row's label takes precedence |
| `fallback` | optional | the rule this one stands in for |

A key part is one of:

- `{ attribute = "corresp" }`: the anchor's attribute, by its bare TEI
  name;
- `{ xml_id = true }`: the anchor's `xml:id`;
- `{ ancestor = "tei-div[data-type=\"ms\"]", attribute = "n" }`: the
  attribute of the nearest ancestor the selector matches;
- `{ text = "_" }`: literal text.

The first three take an optional `regex`, which has exactly one capture
group; the part is what the group captured. A regex is at most 1000 bytes
and may compile to at most 1 MiB.

### Scopes and streams

A rule's **scope** says what its anchors' images belong to. A
`milestone`-scoped anchor governs what follows it, up to the next element
of its name; an `element`-scoped anchor governs its own subtree. `pb`,
`cb` and `milestone` default to `milestone` and refuse `element`, since
they are empty; every other element defaults to `element`.

A **stream container** holds a stream of text of its own: a milestone
inside a `<note>` belongs to the note, not to the main text around it.
`streams` names the containers; an empty list makes the whole file one
stream.

### Companions and fallbacks

An anchor may have several images. **Companions** are distinct images of
one anchor, such as a multispectral image beside the photograph: they come
from several rules that match the anchor, in rule order, or from several
table rows of one key, in row order. **Alternatives** are the same image
on another host: a rule with `fallback = "other"` applies only to anchors
for which `other`, and every rule `other` stands in for, yields no image.
A rule yields no image for an anchor when it forms no key for it, or when
its table has no row for the key; whether a host answers plays no part.

## Image tables

UTF-8 without a byte-order mark, RFC 4180 CSV with comma separators and
lines ended by CRLF or LF, and no blank line. The header is exactly
`key,value` or `key,value,label`.

```csv
key,value,label
g001r,781bc15d-98b5-4f3a-921b-33adccd0e43d,Recto
g001r,5ac3e2f0-1d4b-4f9e-9a1c-2b7d0e6f8a90,Abklatsch
g001v,0f4c9d2e-6b3a-4e1f-8c7d-5a2b1e0f9c3d,
```

A key may have several rows, one image each; the same key and value
twice is refused, naming both lines. A key or value of only dots is
refused. An empty label is no label.

## Loading

The Rebuild loads the image maps the configuration names in its fourth
step, after the TOCs (`load_artefacts` in
`areas/access/datei/store-build/src/rebuild.rs`): `ir::image_map::load`
reads the map and every table it names through the file port. A map or a
table that breaks the format, or a table the layout does not list as
`image-table`, fails the step with `StepFailure::ImageMap`, which lists
every problem with its file and line; nothing of that map is written.

A loaded map's rows are in `image_map`, `image_map_source`,
`image_map_rule` and `image_map_table_row`; loading a map again replaces
them. Applying a configuration removes every image map, like a TOC, and
reports each as `DroppedArtefact::ImageMap`, to be loaded again.
