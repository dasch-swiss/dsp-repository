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

## Viewers

A view's interactive viewers are view configuration, `view.image_viewers`
(JSON at leaf): a list of viewers, each shown in DaTEI's chrome, never in
the edition's grid or tables. A viewer is the **image pane**, beside the
text (at most one per view), or a **modal viewer**, a dialog over the
reading screen. DaTEI owns its viewers: a page that embeds DaTEI's screen
gets no viewer contract of its own and no page-level event; every state a
viewer shows is a URL.

```toml
[[views.config]]
key = "view.image_viewers"
value = '[{"name": "facsimile", "place": "pane", "label": "Facsimile", "roles": ["facsimile"]}, {"name": "zoom", "place": "modal", "label": "Zoom", "options": {"navigator": true}}]'

[project.image_viewer]                # every viewer's options, under its own
navigator = true
```

| Field | |
|---|---|
| `name` | the viewer's name, unique in the view and safe in a URL; triggers and the `viewer` query parameter address it |
| `place` | `pane` or `modal` |
| `label` | its accessible name, and the label of its control |
| `roles` | the image roles it shows; absent: every role |
| `initial` | `first` (default) opens on the first image; `none` opens empty, until a trigger or the route shows one |
| `options` | behaviour options over `[project.image_viewer]` |

The configuration refuses a duplicate or URL-unsafe name, a second pane,
an empty label or role list, and options that are invalid alone
(`min_zoom_image_ratio` above `1`) or over the project's
(`min_zoom_image_ratio` above `max_zoom_pixel_ratio`), naming the view and
the viewer.

`home_fit = "width"` or `"height"` chooses where an image starts: that side
spans the viewer, unless this would enlarge the image past its native
resolution. It does not limit zooming out, which reaches the whole image and
goes on to `min_zoom_image_ratio` of that size (default `0.1`;
shared/image-viewer/README.md, "Home and the zoom-out floor").

At each reading position each viewer renders `shared-image-viewer`'s
`<image-viewer>` over the images `images_in_range` gives for the unit's
ranges, kept to the viewer's roles, in that order
(`viewer::iiif_image_viewer::render_image_viewers_for_chunk`):

- each image's source is its `{service}/info.json`, and its name (its
  label, else `Image n`) and link (the permalink, else the full image) go
  in `source-meta`, so the viewer names the image it shows as its links
  and triggers do;
- its options are `[project.image_viewer]` with the viewer's over them
  (`ViewerOptions::merged`), rendered even when none is set, which opts
  the viewer into the behaviour DaTEI asks of it
  (shared/image-viewer/README.md, "What `options` opts into");
- its id is `datei-iiif-image-viewer-{name}`, and
  `datei-iiif-image-viewer-{name}-{n}` (`n` the unit's position) in the
  preview fragment, as a host may place several units' fragments on one
  screen;
- its accessible label is the viewer's `label`.

An image whose stored addresses are not all `https`, whatever wrote the
read model, is given to no viewer, neither among the unit's images nor as
the image a route selects; links and thumbnails leave it out alike
(`BoundImage::is_https`).

A unit no image overlaps gets an empty viewer, and so does every unit of
an edition with no image map. Only a screen that shows a viewer loads the
viewer's script, from `{base}/_static/image-viewer/`. Rendering makes no
request: the reader's browser asks the IIIF host for each image.

Without JavaScript a viewer is its light-DOM fallback,
`datei-iiif-image-fallback`: a thumbnail of the image it opens on
(`full/,240/0/default.jpg`, which IIIF Image API 2 and 3 both accept),
linking to it, then a list of links (`datei-iiif-image-links`) to the
further images, each named by its label, else `Image n`. With
`initial = "none"` every image is a link. Labels and addresses
are raw in the read model and escaped where they are written.

### The image pane

The reading screen puts the pane beside the text:
`div.reading-body { (drawer) div.datei-reading-split {
section.reading-text { div.edition } aside.datei-image-pane } }`, the aside
named by the viewer's label and `data-ignore`. A view without a pane keeps
`div.reading-body { (drawer) section.reading-text { div.edition } }`. Text and pane share the free width 1:1 above their
minimum widths, the chrome tokens `text-min-width` (`30rem`) and
`image-pane-min-width` (`20rem`); a page-width view's text stops at
`page-measure` and the rest goes to the pane. When both minimums do not
fit beside the drawer, the pane wraps below the text; the drawer never
wraps. Beside the text the pane stays in view while the text scrolls,
as high as the reading area (`100cqh`), and its viewer fills it; at
800px and below, where the whole screen scrolls, it is `min(70vh,
40rem)` high.

The reader hides and shows the pane with a control in the unit
navigation: a GET form to the unit that keeps the reading state, setting
`pane=off` to hide it. `pane=off` is carried state, like `hide-slot`: the
arrows, the TOC, the panel and every form keep it, on a view that has a
pane. A hidden pane is not rendered.

### Modal viewers

Each modal viewer is DaTEI's popover dialog (`div.datei-popover
.datei-image-modal[popover]`, named by its label), placed after the
reading scroller, and opened by its button in the unit navigation
(`popovertarget`, no script). A modal the route selects (below) is in
the first response like every modal, and `data-init` opens it on load
(`showPopover()`). Every modal closes with its close button
(`popovertargetaction="hide"`), in place. Closing the modal
whose name the address's `viewer` holds replaces the address by the
route without `image` and `viewer` (`history.replaceState`); the handler
reads both from the modal's `data-viewer-name` and `data-close-href`.
Opening a modal moves focus to its close control (`autofocus`), and
focus left on the page's body or inside the modal when it closes
returns to its button
(`datei-image-modal-{name}-opener`). A modal's viewer is `lazy`: it
starts once the modal is shown. The preview fragment renders the modals
closed, each after its button.

### The route of an image

`image={route_key}&viewer={name}` on a reading route shows that image in
that viewer: the viewer opens on it, at its place among the unit's
images when it is one of them, else alone, and a modal opens on load. The
route key is `image.route_key` (16 lowercase hex digits, derived at
resolve and kept by a rebuild). The image must be anchored in one of the
view's TEI files in a role the viewer shows (`image_by_route_key`); an
unknown key, an image out of the viewer's reach, an unknown viewer and a
hidden pane all render the unit as without the parameters. `image` and
`viewer` are read from the request alone and never carried, so the next
unit opens on its own initial image.

### Theme

The viewer's colours are chrome tokens (`chrome_contract::TOKENS`), set
by a project's theme like any other; `chrome.css` maps them onto the
viewer's own hooks:

| Token | Viewer hook | Default |
|---|---|---|
| `iiif-image-stage` | `--iv-stage`, the background behind the image | `#111111` |
| `iiif-image-control` | `--iv-control`, the text of the viewer's toggles and panels | `#ffffff` |
| `iiif-image-control-bg` | `--iv-control-bg`, their background | `rgba(20, 20, 22, 0.82)` |
| `iiif-image-focus` | `--iv-focus`, the focus outline inside the viewer | `#ffffff` |

The hooks assume a dark stage: a theme keeps the control text at 4.5:1
on its background and the focus outline at 3:1 on the stage and the
panels. The chrome gives the viewer its box (the pane's, or in a modal
`min(56rem)` by `min(75vh, 48rem)`); an edition's CSS does not style it.

## Thumbnails and links

Any element can show the images governing it (`images_for_nodes`: the
ranges that contain it, in any stream) as **thumbnails** or **links**,
and each one can show its image in a viewer of the view. Two places
paint them, with one spec:

- a table cell or a band cell, through the value part `iiif_image`:

  ```json
  [{ "type": "iiif_image", "display": "thumbnail", "height": 96, "viewer": "facsimile" }]
  ```

- a text slot, through the element field `elements.{name}.iiif_image`
  (JSON at leaf), for every element of that name:

  ```toml
  [[views.config]]
  key = "elements.pb.iiif_image"
  value = '{"display": "link", "text": "Facsimile", "roles": ["facsimile"], "viewer": "facsimile"}'
  ```

| Field | |
|---|---|
| `display` | `thumbnail` or `link` |
| `roles` | the image roles painted; absent: every role |
| `labels` | the image labels painted; absent: every image |
| `height` | a thumbnail's height in pixels, 16 to 800; absent: 120 |
| `text` | a link's visible text; absent: the image's name |
| `viewer` | the viewer a click shows the image in; absent: plain links |
| `class` | a class added to the group |

Each image that passes the filters becomes one `<a href>`, in the order
`images_for_nodes` gives, inside one `<span class="datei-iiif-image">`
with nothing between them in the markup; the chrome sets them apart, and
the group apart from the text around it, with a margin. The href is the
image's permalink, else its full image, or for a trigger its route
(below), so every thumbnail and link is a real link; an image whose stored address is not `https` gets no
thumbnail or link. A thumbnail is an `img` of the IIIF
size `full/,{height}/0/default.jpg` (valid in Image API 2 and 3),
`height` pixels square with `object-fit: contain`, loaded lazily and
without a referrer, like the viewer fallback's thumbnail. The image's name (its label, else
`Image n`, the anchor's number) is a thumbnail's `alt`, and a
link's text when it has no `text`. A link whose `text` differs shows that
text, followed by `, {name}` in a visually hidden
`<span class="datei-iiif-image-label">`, so its accessible name starts
with what it shows (WCAG 2.5.3, Label in Name). An
element no image governs gets no group. Every value is escaped where it
is written.

In a text slot the group sits inside the element, right after its start
tag, so it shows and hides with the element; an element reopened above a
unit, or a milestone carried into it, is not at its own place and gets
none. The group is left out inside an element that is itself a link (an
entity or reference link), since a link cannot hold a link. Its text is
not selectable (`user-select: none`), and the text of a unit is
otherwise unchanged.

### Triggers

A thumbnail or link whose `viewer` names a viewer of the view that shows
the image's role is a **trigger**: a link to the route of the image
(above) on the unit on screen, `{the unit's reading route}?{reading
state}&image={route_key}&viewer={name}`, with the reading state the
arrows carry but `pane=off`, so a trigger followed while the pane is
hidden shows it with the image. Without JavaScript it is that navigation.
It also carries `shared-image-viewer`'s trigger protocol
(shared/image-viewer/README.md, "Triggers"): `data-iv-target`, the
viewer's id; `data-iv-source`, the image's `info.json`; `data-iv-label`,
its name; `data-iv-href`, the image's own address. With JavaScript a
primary click without modifier keys shows the image in that viewer in
place, opens a closed modal, and replaces the address with the trigger's
route (no history entry), so a reload or a bookmark shows the same
image; back and forward stay at the unit level. A modified click opens
the link.

The painter does not know the unit's route, and prepared navigation
stores painted rows, so it writes the mark `UNIT_ROUTE_MARK` where the
route goes; `fill_unit_route` fills it at the end of the render from the
surface's route (`EntityLinks::unit_route`). A surface with no reading
route (the preview fragment, the reproduction dump) gets the image's own
address in the `href`, and there a trigger targets an id the screen does
not hold, so it stays a link to the image.

The target is resolved from the view's configuration
(`ir::image_viewer::trigger_context`), never from what a request shows,
so painted rows replay and prepared navigation stays valid; its
fingerprint covers each view's viewers. A viewer the view lacks, or one
whose roles leave out the image's role, leaves the link plain. The
configuration refuses a part or field that names a viewer the view does
not have, naming the view and the viewer.

Bound images reach a table painting as `DtNodeBindings.images`, read for
every firing at once (`images_for_nodes`: one ordered range read per
file) and only when a cell of the table or a band uses the part.
