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
stream. The exact ranges are under [Governed ranges](#governed-ranges).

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

## Resolving

The images a map yields are derived state: `ir::image_resolve` binds them
to their anchors from the loaded nodes and the map's rows, into the
tables `image` and `image_anchor`, and writes nothing to the nodes or
their attributes. It runs over every file when a map is loaded and when
derived state is rebuilt, and over one file when that file is loaded,
for every loaded map; without a map, loading a file resolves nothing.
Every write clears the search index, the fields and the prepared
navigation, which read these rows; the prepared navigation's fingerprint
also has an `images` part. Loading a file again, or deleting it, removes
the images only that file's anchors bound; an image another file binds
stays. Image ids are assigned in the order below; a later resolve may
renumber an image, so an id is no address.

For each rule and file, the anchors are the elements of the selector's
name, in any letter case, that the selector matches. A rule forms an
anchor's key from its parts; the `xml_id` part reads the `xml:id` as
the TEI gives it, even where a duplicate is stored with a suffix. A
source without a table yields one image per key; a source with a table
yields one per row of the key. An image is one address of one source of
one map, so two anchors with the same key bind the same image.

An anchor's images come in rule order, then table-row order. An image's
label is its table row's, else its rule's. Each anchor is numbered by its
place among its file's anchors of its role, in the order the images are
read (below), every stream and map included: the number an unlabelled
image is named by, `Image n`, wherever it is shown. Removing a map
numbers the other maps' anchors again. The number is per file, so a unit
over several files can show two unlabelled images of one number.

### Governed ranges

Each anchor governs a closed range `[from, to]` of positions in its own
file, independent of how a view chunks the file:

- An `element`-scoped anchor governs its subtree.
- A `milestone`-scoped anchor governs from itself up to just before the
  next element of the same name **in the same stream**, whether or not
  that element anchors an image. Without one, it governs to the end of
  its stream: the end of its stream container, or of the file for the
  main stream. A range never crosses the end of its file.

An anchor's **stream** is the innermost enclosing element its rule names
as a stream container, or the file's main stream when none encloses it.
So a `<pb>` inside a `<note>` neither ends the main text's page nor is
ended by it, and a `<pb>` in the `teiHeader` stays in the header.

### Reading the images

`ir::image_query` reads the bound images through `image_anchor`'s own
range index, never through the nodes:

- `unit_ranges` gives the ranges a unit covers: a chunk's range (with
  the content before the first boundary when the first chunk absorbs
  it), each bound file whole for a view with no chunking, and for a
  driven window the subtree of each cell node, merged per file, in the
  files' order in the view. It reaches the unit at its display position
  through the view's order index.
- `images_in_range` gives the images whose range **overlaps** one of
  them: of anchors in the main stream only, each image once. A unit
  therefore shows the page it begins on even when it holds no `<pb>`,
  and every page it crosses; an anchor in a note stream does not join a
  unit's images.
- `images_for_nodes` gives, for each of a set of nodes, the images whose
  range **contains** it, of anchors in any stream: a node inside a note
  gets the main text's page and the note's own, an enclosing range
  first. It reads each file's anchors once, over the span of that file's
  nodes.

Both order the images by their ranges' order (for a unit, the files'
order in the view), the anchors' document order, the map's name, then
rule and table-row order.

### The report

A map's load reports what the resolve found, without failing:

| Category | |
|---|---|
| rules that matched nothing | rules whose selector matches no element of any file |
| anchors whose key has no table row | the anchor and its key |
| table rows nobody used | the table, line, key and value |
| empty keys | anchors where a part read no value, or the key is empty |
| regexes that did not match | the anchor and the value |
| keys of only dots | the anchor and its key, which binds no image |

Each category lists its first 20 entries, in file and document order,
and counts them all (`ImageMapReport`, in the map's `LoadReport` and so in
the Rebuild's report). A rule naming a source its map does not have is
no entry: the map is refused when it is loaded.
