# DaTEI

The Access Area's third capability: a hypermedia server presenting TEI-based digital editions, one project per route prefix. Its store is a derived read model (ADR-0008), rebuilt from empty from the files its port serves, the project's Configuration among them. Shared terms are in [`../CONTEXT.md`](../CONTEXT.md) (Access Area) and the root [`CONTEXT.md`](../../../CONTEXT.md) `## Shared` (Project, Shortcode, file vocabulary); the display vocabulary is under *What a reader moves through* below.

## Language

### The two halves

**Presenter**:
The read-only public server, DaTEI's only surface in this repository: `datei-server` with its views in `datei-web`. It renders views over the Read model and never writes it.
_Avoid_: the viewer.

### What a project is made of

**Configuration**:
One TOML document per project, `datei.toml`, the sole authority on how its edition renders; deposited like the Edition files and read through the port (ADR-0012). It is a `ConfigDoc`, the format DaTEI defines, and carries the project's **Theme**. DaTEI reads it through the File source's `configuration()`, and only in the current format (its `[meta]` `schema_version` and `config_format_version` those of the DaTEI that reads it), a deviation ADR-0009 records. Its presence in the project's current generation makes `media`'s port list the project, and so makes it a DaTEI project. The Presenter reads it and never writes it. Neither the ODD nor the Project CSS may override it.
_Avoid_: YAML, KDL (CPE's language), settings, "the user's configuration".

**Default configuration**:
The configuration a report must reproduce with to count as a DaTEI defect: one published View over the case's files, and nothing set for the topic under report beyond DaTEI's defaults. What counts as set, per topic, is listed in `docs/src/datei/judging-a-report.md`, "The procedure", step 3.
_Avoid_: the shipped configuration, an empty configuration (a project needs one published view).

**Edition file**:
A TEI file the project handed over and the archive preserves; DaTEI reads its bytes through its port and never from a file under its own directory.
_Avoid_: witness (a column of a File-driven view, below), media file, source, asset.

**ODD** / **Project CSS**:
The project's TEI customisation and its own stylesheet, handed over beside the Edition files and read to preset the Configuration; the ODD also stamps derived marker classes onto the loaded nodes, which the Configuration's styles may target. Never authoritative on rendering.
_Avoid_: schema (Chischtli's Shape validation is also one), the styles (Applied CSS is what the browser gets).

**Driving file**:
A TEI artefact declaring the units of a file-driven view and which nodes of the Edition files align across its columns, loaded verbatim and never derived; asserted editorial fact, not operator preference. Deposited, whoever authored it, and read through the port (ADR-0012).
_Avoid_: mapping (the **File mapping**), config.

**Table of contents**:
A TEI artefact declaring how a project's units are navigated: a tree of entries whose leaves name a window of a view. Deposited and read through the port (ADR-0012). Editorial pages are planned as an extension of it.
_Avoid_: navigation file, index (a Full-text index is Chischtli's).

**Image map**:
A TOML file in a format DaTEI defines, naming where an edition's IIIF images live (sources, each with a URL template on a fixed `https` host and a IIIF Image API version) and which elements anchor them, by selector, with how each anchor's key is formed, a role, a scope and fallbacks. Deposited, whoever authored it, and read through the port (ADR-0012); a loaded artefact like a Driving file, never derived. One that breaks the format is refused with every problem by file and line. DaTEI stores the images' resolved addresses, never their bytes, and writes nothing of them to the loaded nodes. `docs/src/datei/images.md`.
_Avoid_: facsimile file, image config, manifest (a IIIF manifest, or `media`'s **File manifest**).

**Image table**:
A CSV file (`key,value[,label]`, RFC 4180, no blank line) that an Image map's source names: each row is one image of the key, so a key may have several. Exports from other systems are converted into one by a project's script; DaTEI reads no other format.
_Avoid_: lookup, export.

**Governed range**:
The part of its file an image's anchor gives its images to, derived from the Read model's nodes: for a milestone such as `<pb>`, up to just before the next element of its name in its stream (the content of a stream container such as `<note>`, or the file's main text); for any other anchor, its subtree. Independent of a view's units: a unit shows the images of the main-text ranges it overlaps, a node those of the ranges containing it. `docs/src/datei/images.md`.
_Avoid_: page range, facsimile range.

**Image pane**:
The View's image viewer beside the text, in DaTEI's chrome, never in the edition's grid: at most one per View (`view.image_viewers`, `place = "pane"`), named and labelled there, showing the images whose governed ranges overlap the unit, kept to its image roles. It shares the width with the text, stays in view while the text scrolls, moves below the text when both do not fit, and the reader can hide it (`pane=off`, carried). `docs/src/datei/images.md`.
_Avoid_: viewer slot, facsimile column, sidebar.

**Modal viewer**:
An image viewer of the View (`view.image_viewers`, `place = "modal"`) shown as a dialog over the reading screen, opened by its button in the unit navigation, by a Trigger, or by a Trigger route that names it, which opens it on load. `docs/src/datei/images.md`.
_Avoid_: popover viewer, lightbox.

**Image link**:
A thumbnail or text link to one image governing an element, painted by the value part `iiif_image` or the element field `elements.{name}.iiif_image`: a real link to the image's permalink, else its full image (a Trigger links its Trigger route), named by the image's label, or, for a link whose visible text differs, by that text followed by the label. `docs/src/datei/images.md`.
_Avoid_: image button.

**Trigger**:
An Image link whose spec names a viewer of its View that shows the image's role: a link to its Trigger route, carrying `shared-image-viewer`'s trigger protocol, so that with JavaScript a primary click shows the image in that viewer in place. Its target is resolved from configuration (`TriggerContext`), never from a request; any other Image link stays plain. `docs/src/datei/images.md`.
_Avoid_: opener.

**Trigger route**:
The reading route of the unit on screen with its reading state and `image={route key}&viewer={name}`: it renders that image in that viewer of the View (a Modal viewer opening on load), and is what a Trigger links and, with JavaScript, puts in the address bar in place of the current one. `image` and `viewer` are never carried to another unit. `docs/src/datei/images.md`.
_Avoid_: deep link, image URL.

**Editorial page** (planned):
A page of the edition's own prose, an introduction or an about page, declared through a Table of contents.
_Avoid_: narrative (CPE's Markdown), landing page (ADR-0005's term; no persistent identifier resolves to DaTEI yet).

**Theme**:
A project's restyling of DaTEI's chrome (the header, navigation, search and controls around the edition's text), carried in its Configuration as `[project.theme]`: token overrides, bundled font families, a logo SVG, a home URL and the theme's own CSS, written against the Chrome contract. It never restyles the edition's text. Each field is checked on its own and what is valid is kept, so one malformed field never fails the Configuration; the CSS loses resource loads, `@import`, `@layer`, viewport `@media` and selectors reaching into the edition, and the logo is reduced to an allow-list of SVG elements. The Rebuild stores it with the Configuration; it is served as `{base}/{shortcode}/theme.css` and `{base}/{shortcode}/logo.svg`, and loads only the fonts DaTEI bundles, from `{base}/_static/fonts/`.
_Avoid_: skin, Project CSS (the edition's stylesheet), styles (the Configuration's styles of the edition's text).

**Chrome contract**:
What a Theme may restyle (`chrome_contract`): the chrome's tokens, parts and states, with a fingerprint over them. A Theme names the fingerprint it was written against; one that names another is a break, reported, with the Theme's valid part still served. A Theme is checked against the contract of the DaTEI the server runs.
_Avoid_: design system (Mosaic's), API.

### How a project's files are named

**Logical path**:
A file's path in the edition's own directory tree, with spaces, umlauts and folders as the edition has them. It is DaTEI's identity for a file: cross-references, ODD includes and durable ids use it, the File source serves a file by it, and it is the key of the File mapping and of `media`'s File manifest, compared exactly. No Logical path is reserved: an Edition file may be called `file-layout.xml` or `datei.toml`. It is relative, uses `/` separators and has no empty, `.` or `..` segment, no leading `/`, no drive letter, no `\` and no NUL.
_Avoid_: file name (ambiguous, see Flagged ambiguities), stored name.

**Stored name** (`media`'s):
The name under which `media` holds a file in a project's generation, `<shortcode>/<generation>/<stored name>`: for a file the VRE bridge downloaded, the VRE's internal name, flat; for a shipped input, its path in the project's inputs directory. `media`'s adapter finds it through the File manifest and holds it to CPE's strict name rule. DaTEI never sees a Stored name: it asks for a file by Logical path.
_Avoid_: original file name (the name the file had when uploaded to the VRE, which DaTEI never uses), logical path.

**File layout**:
`file-layout.xml`, read through the File source's `layout()`: every file of the edition by Logical path and role (edition, odd, css, driving-file, toc, image-map, image-table). Its SHA-256 values are advisory: a mismatch is a warning naming the file, never a refusal. It is not a file of the edition, so its name is not reserved for one.
_Avoid_: manifest (the **File manifest**), index.

**File manifest** (`media`'s):
`file-manifest.json` in a project's generation, written by the VRE bridge (`file-manifest`, version 1): for each Logical path, either the Stored name of the downloaded or shipped file or the IIIF reference of an image, with the IRI of the VRE resource it came from, or none for a shipped input. `media`'s adapter reads it to map a Logical path to its Stored name, and refuses what does not fit (`../media/CONTEXT.md`, `LiveDateiFiles`). DaTEI does not read it, and nothing in DaTEI depends on it: its IIIF references are no input of an Image map.
_Avoid_: layout, mapping (the **File mapping**, which the bridge reads and DaTEI does not).

**File mapping**:
The document, made by hand when a project's DaTEI presentation is set up and one of the VRE bridge's shipped inputs, that maps each Logical path to one source of its file (`file-mapping`, version 1): the IRI of the VRE resource holding it (`iri`), or, for an Image map or an Image table, a file the project ships beside the mapping (`input`, its path in the inputs directory). The bridge resolves each IRI, checks each input is shipped, and writes the File manifest from it; DaTEI never reads it. An IRI survives replacing the file on the same resource; how an author finds the IRIs is theirs.
_Avoid_: manifest, Driving file.

**Ready token**:
The file the VRE bridge replaces with one rename once a project's new generation is written, naming that generation and recording the project's provenance (`areas/deposit/ADR-0005`); its name and types are in `shared-stand-in`. A project without the token is not complete, and the port does not list the project; `media`'s adapter reads it to find the generation a File source pins, and DaTEI does not read it.
_Avoid_: ready, marker (DaTEI's own `<shortcode>.rebuilding`, below), lock.

### How it is served

**DaTEI's port** (`DateiFiles`, in `datei-ports`):
Keyed like CPE's `DepositedFiles`: `projects()`, the projects whose current generation holds `datei.toml`; `project(shortcode)`, a **File source** pinned to the generation current when it is created; and `subscribe(listener)`, through which it makes each **Announcement**. It lists no files. `media` implements it.
_Avoid_: file port, the media port.

**File source** (`FileSource`):
The trait in `datei-ports` the Rebuild reads one project through: `layout()` serves the File layout, `configuration()` the Configuration, and `file(&LogicalPath)` each file of the edition by Logical path, whole or refused, with *not found* distinct from *unavailable*. In this repository `project(shortcode)` returns one, and every file it serves comes from the one generation it pinned, so a Rebuild never mixes two refreshes; `media`'s adapter maps each Logical path to its Stored name behind it. `ProjectFiles`, in `datei-core`, reads the File layout through it.
_Avoid_: port (the File source has no projects), file system.

**Rebuild**:
Building a project's Read model from empty, in six steps: load the Edition files (with the ODD and Project CSS) through the File source, apply the Configuration, compute derived state, load the Driving files, Tables of contents and Image maps, build the search index and the fields, prepare navigation. The image resolve pass binds each Image map's images to the Edition files when the map loads; it runs again for a file when the file loads and for every map when derived state is computed, so a map is bound to the nodes as they are. Navigation's table painting is pure functions in `datei-core` over what `datei-store` reads, so the Rebuild names no rendering crate. Runs when a project is activated and is the only writer of the Read model, in `datei-store-build`, apart from the one write in `datei-store` that finishes a built model.
_Avoid_: ingest (the OAIS functional entity inside the Archive Area), transformer, import, restore.

**Read model**:
The project's SQLite database, `<shortcode>.<n>.sqlite` in the directory `DATEI_READ_MODEL_DIR` names: loaded, configuration and derived tables plus the loaded artefacts, in the sense of ADR-0008. Built under another name and renamed into place when finished, each build under a number `n` of its own, so a model's file never changes under its readers; disposable, never committed, never shipped in the image, never repaired in place. Rebuilt from empty at every start, and when `media` announces the project, after the served model is dropped; a dropped model's file is deleted once its last reader drops it.
_Avoid_: IR (fine inside the code; as a concept name it says nothing about ownership), IR database, snapshot, bundle.

**Project state**:
What DaTEI knows of a listed project, one of three: **pending**, until its Read model is built; **ready**, when the model and what the Presenter loads with it (views, search, finders, the Project name and the Theme) are swapped in; **failed**, when its Rebuild or that loading failed with no model served, or its **Rebuild marker** (`<shortcode>.rebuilding`) shows two interrupted builds in a row; an announced project is pending while it is rebuilt, and failed when that rebuild fails. A pending or failed project answers 503 with `Retry-After`; before DaTEI has asked its port for projects, every DaTEI route does. Projects are built one at a time, in the background, after `access-server` has bound its port, and again on each **Announcement**, a ready project pending while it is rebuilt; how errors are handled then is in `docs/src/datei/operations.md`.
_Avoid_: loading, offline, disabled.

**Announcement**:
The port telling DaTEI the Shortcode of a project whose current generation appeared, changed or went, through the `ChangeListener` DaTEI subscribes; `media` makes one for each change its Ready-token poll (root `CONTEXT.md`) sees. It carries the Shortcode alone, which may name a project `projects()` does not list, and DaTEI asks the port for the rest: the project is rebuilt (its served model dropped first, so it answers 503 meanwhile), added, or **Withdrawn**.
_Avoid_: event, notification, reload, refresh (the bridge's).

**Withdrawn**:
A project an Announcement found gone: the port answers `UnknownProject`, or its current generation holds no `datei.toml`. DaTEI drops what it served and the project becomes an Unknown project, answering 404. No other error withdraws a project.
_Avoid_: deleted, removed (the bridge's), unpublished, hidden (a Hidden project still serves).

**Rebuild marker**:
The file `<shortcode>.rebuilding` beside the Read models, holding an attempt count and a start time: written before a project's build starts, at start or on an announcement, and removed when it ends, so one survives only when the process died during the build. One that shows two interrupted builds in a row makes the project failed without a build, at start and on announcements alike, until an operator deletes it and DaTEI restarts. It works only where `DATEI_READ_MODEL_DIR` survives a restart.
_Avoid_: lock, Ready token (`media`'s).

**Project name**:
The name DaTEI shows for a project, asked of DaTEI's second port, `ProjectNames` in `datei-ports`, which DPE answers from its project metadata through `dpe-store` (ADR-0009). A project DPE has no name for shows its Shortcode. It is read once per build, so a name DPE gains later shows after the project's next build.
_Avoid_: label, title (a view's or a unit's).

### What a reader moves through

**View**:
One configured rendering of a project, with its own slug, Display unit, styles and page setup; a project has one or more. Its pages are under `{base}/{shortcode}/{view}`.
_Avoid_: edition (for a view or a project).

**Display unit**:
What a View's reader moves through one at a time. Its kind, chosen when the View is made and fixed after, says where the units come from: `file_based`, whose units are Chunks, or the whole View when it has no chunking; or `file_driven`, whose units are Windows. A unit is served at `{base}/{shortcode}/{view}/chunk/{n}`, `n` its position in the View's display order.
_Avoid_: page (paper, web page or `<pb>`), view type, mode.

**Chunk**:
A unit of a file-based View: a split rule's piece of one Edition file, or the subtree of one node a container definition matches; one file, one contiguous span.
_Avoid_: segment, page.

**File-driven view**:
A View whose units its Driving file declares: each Window is a unit, and the Witnesses of the Driving file are its columns.
_Avoid_: mode (the Display unit's kind makes a View file-driven).

**Window**:
A unit of a File-driven view: one `<linkGrp>` of its Driving file, identified by its `@xml:id`, whose alignments (`<link>`, `<ptr>`) say which nodes of the Edition files go together. It holds the nodes in the subtrees of the nodes its alignments resolve to.
_Avoid_: container (a file-based View's chunking), page.

**Witness**:
One column of a File-driven view, declared by `<witness xml:id>` in its Driving file; the columns are the ordered union of every Window's `@domains`. An Edition file may hold several Witnesses, or one Witness may span files.
_Avoid_: source, version, Edition file.

**Band**:
One horizontal strip a File-driven view paints for an alignment of a Window, by a band definition in the View's configuration: a guard deciding which alignments it paints, and what each column shows. An alignment may paint several Bands, one per matching definition.
_Avoid_: row.

### Inside the engine

**Preview**:
The HTML fragment of one unit, rendered by the Presenter's own functions without the page around it: the View's configured value variants, no search marks, entity links addressed through `EntityLinks::preview`, and the View's image viewers (`preview_viewers`). `render_preview_fragment` renders it over a `ReadHandle`, from any connection of a read model; the reproduction tool's `--dump-preview` writes it for every unit of the served Read model.
_Avoid_: draft, sample render.

**Writable handle**:
An `IrDb` opened for writing, which the Rebuild and tests use, as against the read-only `ReadModel` the Presenter serves from.
_Avoid_: admin, admin handle.

**Loaded state** / **Derived state**:
The two kinds of row a Read model holds besides its Configuration: the loaded state is the Edition files turned into rows by load (`source_files`, `nodes`, `attributes`, marker classes); derived state is a pure function of the loaded state and the Configuration (the route map, chunk rows, the search index, the fields, prepared navigation). A **loaded artefact** is a Driving file or Table of contents, loaded verbatim. Bare "loaded" names none of them.
_Avoid_: parsed, cache, computed (for derived state).

**Chunking**:
How a `file_based` View divides its files: `split` (each file by its own **Split rule**), `container` (one Chunk per node matching a **Container** definition, in every file) or `none` (one unit over every file). Chosen when the View is made. The **Route map** (`route_map`) holds the resulting Chunks, each rooted at its **Chunk root** node.
_Avoid_: granularity (the config keys' spelling), segment, page.

**Chunk preset** / **Persisted chunk state**:
The sort keys and label generator of a View, read only when Chunk rows are written; and the order and label per Chunk (`chunk_orders`, `chunk_labels`) that readers see. The Configuration carries the persisted state, and the Rebuild writes it back over what the preset generated.
_Avoid_: bare "Layer A" / "Layer B" in prose ("Layer N" with a number is the CSS layers').

**Extracted, Edited and Applied CSS**:
The three CSS layers: Extracted CSS (Layer 1) is generated from the ODD's processing model and the Project CSS (`extract_layer_one`) when a View's edited styles are seeded or reseeded (`seed_edited_css_for_new_view`, `reseed_edited_css_from_extracted`), never by the Rebuild; Edited CSS (Layer 2, `view_edited_styles`) is the copy the Configuration carries and the sole source of a View's styles; Applied CSS (Layer 3) is what the browser gets, composed from it.
_Avoid_: user CSS, final styles.

**Alignment**:
One declared locus of a Window: a `<link>`, which says N nodes correspond (its targets positional, one per column), or a `<ptr>`, which assembles one node into the Window. Its **alignment kind** (`link` or `ptr`) says which element declared it; its **alignment type** is the Driving file's own `@type`, which DaTEI defines none of. The **axis** is the ordered union of every Window's columns; a **cell** is one target of an alignment; a **guard** is the test that decides which alignments a Band definition paints.
_Avoid_: row, line, verse (for an alignment).

**Durable id**:
An element node's citable identity, `{file-token}~{body}`, computed once at load, stored in `nodes.durable_id`, emitted as the HTML `id` and resolved by `?at=`. Never parsed by a consumer.
_Avoid_: key, durable key.

**Marker class**:
A class load stamps on a node for CSS specificity, not meaning: `datei-no-*` cascade-preservation markers reproduce an ODD's first-match-wins order. The **highlight marker** (`datei-highlight`) is stamped per request from the **selection** (`elem`, `attr`, `attr-value`) when its intent (`hi`) asks for it, never persisted.
_Avoid_: behaviour class, highlight class.

**Search profile**:
A project's tokenization **rules** (per element, with optional attribute and ancestor predicates, the most specific winning) and spelling substitutions; the default ships as data. The engine turns a View into **search strings**: one token sequence per **reading** of a **segment**, each token in its **diplomatic form** (as the source has it) and its **normalized form** (folded, substitutions applied).
_Avoid_: search config.

**Realisation**:
A named dimension, declared once per project in the Configuration's `[[realisation]]` list, in which places in the text take different forms: spelling (`w/@norm`), corrections (`choice/sic|corr`), deletions (an optional `del`). Each of its **places** is an element with exactly one of an attribute (value kind), two or more form children (pair kind) or `optional = true`. In user documentation the whole subject is *textual realisation*.
_Avoid_: variant (the apparatus's word), reading (one search string), rendering.

**Level**:
One option of a Realisation, named mechanically after where its form comes from: `text` for the element's own content, the attribute's name, a form child's name, or an optional element's name and `none`. A level is selected per Realisation, by the active toggle option, else the View's `view.realisation` setting, else the Realisation's project `level`; `all` selects none and is a selector, never a level. A selected level is stamped on the edition wrapper and decides spacing and landing marks; it never hides anything, CSS does. A level is presentation, not redaction: every form stays in the HTML and in search, so content that must not be published is withheld in the source.
_Avoid_: mode, state (a toggle's), version.

**Substitution**:
A View's opt-in, per value Realisation, to print the selected level's form as the element's text; the element and its attributes stay, the replaced text is kept as `data-datei-form-text`. Element forms are never substituted.
_Avoid_: text from attribute (the rule it replaces), replacement.

## What the port serves

The files of one project, from the one generation its File source pinned: the Configuration and the File layout through their own methods, and the Edition files, ODD, Project CSS, Driving files, Tables of contents, Image maps and Image tables by Logical path; and the list of projects whose current generation holds a Configuration. DaTEI needs none of the archive-shaped facts CPE's port serves and declares no port against `sync`. The provider is the Access Area's `media` capability, the Access bucket's only consumer; a TEI file's or a TOML document's Service File is the file itself (ADR-0003, ADR-0012). Until the bucket exists, `media` serves the stand-in directory `MEDIA_DATA_DIR`, into which the VRE bridge (P-DEV-301) writes a project's text files (TEI, ODD, CSS) from the VRE, the Configuration, File layout and the files the project ships for its configuration (an Image map, an Image table) under their paths, and the File manifest beside them, and the Ready token with them; each refresh is a new generation that the bridge makes current by replacing the Ready token. `media`'s adapter maps each Logical path to its Stored name through the generation's File manifest. An edition's images stay on their IIIF hosts, the VRE's among them, and the reader's browser fetches them from there at the addresses the Image map resolves to (ADR-0012). DaTEI never reads that directory itself, and knows nothing of the bridge. The port serves no rights: DaTEI's Read model stores none and the Presenter filters on none until `media`'s port serves the rights the VRE bridge records (ADR-0013), which ADR-0009 accepts because the bridge downloads only what the VRE serves publicly.

## Relationships

- One DaTEI project presents exactly one contract **Project**, keyed by its **Shortcode**, under its own route prefix.
- A project has one **Configuration** (with zero or one **Theme**), one **File layout**, one or more **Edition files**, zero or one **ODD**, zero or more **Project CSS** files, zero or more **Driving files** (one per file-driven view), zero or more **Tables of contents** (one per view is possible) and zero or more **Image maps**, each with zero or more **Image tables**; all of them deposited.
- Every file of a project has one **Logical path**; in `media` it also has a **Stored name**, which `media`'s **File manifest** joins to it. The **File mapping** is what the bridge builds the manifest from.
- A **Rebuild** produces exactly one **Read model** per project from those, through a **File source**; the **Presenter** reads it and nothing else.
- Each listed project has one **Project state**.
- DaTEI declares two ports: `DateiFiles`, which `media` implements (ADR-0012), and `ProjectNames`, which DPE's `dpe-store` implements (ADR-0009). A project has one **Project name** or none.

## Boundary commitments

**How these commitments change.** What an edition brings and wants is not known in advance, so DaTEI starts permissive: it keeps encoding, meaning and presentation apart, and turns what it can decide into defaults the Configuration can override, never into requirements. A default may later become a rule, a requirement every edition must meet, once the onboarded editions show it holds for all of them and those who onboard editions can meet it; a rule simplifies DaTEI. Tightening is a decision, not a code change: the commitment it affects is rewritten with the evidence, its enforcement is added, and existing configurations are lifted (`convert_config`). Code never turns a default into a requirement on its own.

- The Read model is fed by the port only, the Configuration included. Nothing under DaTEI's directory is a Configuration, an Edition file, an ODD, a Project CSS, a Driving file, a Table of contents, an Image map or an Image table, and DaTEI has no project folders (ADR-0009). Target enforcement: one test that rebuilds from empty against a `Fake<Port>` and asserts what the Presenter serves is unchanged (ADR-0008); review until then.
- The Presenter never writes the Read model. The Rebuild, in `datei-store-build`, is its only writer, apart from the step in `datei-store` that finishes a built model (checkpoint, journal mode, close), which `datei-server` calls after the Rebuild and which adds no rows.
- `datei-web` and `datei-core` name no database crate; `datei-ports`, `datei-core` and `datei-store-build` do no filesystem work (ADR-0009).
- DaTEI reads nothing from `sync` and never opens Chischtli.
- DaTEI asks for files by Logical path only; it reads neither the File manifest nor a Stored name, which are `media`'s (ADR-0009).
- A project fails alone, as for CPE (ADR-0007): a project whose Rebuild fails answers 503 on its own prefix while every other project keeps serving.
- The Presenter honours a **Hidden project** (`../CONTEXT.md`) with the same four obligations as CPE, using the set of Shortcodes the composition root hands it from `ACCESS_HIDDEN_PROJECTS`; it reads no variable of its own for this. The root hands the set upper case; the Presenter upper-cases it again, as CPE does, so a host that does not still hides the project.
- **TEI is a reference, never a gate.** DaTEI reads an edition by TEI P5 for what its encoding means and for its defaults. An edition that departs from TEI P5 (an element where TEI does not allow it, a missing attribute, an element outside the TEI namespace) loads and renders as encoded; it is never refused for departing from TEI. A file that is not well-formed XML does not load. TEI is not a closed set: a project extends it with elements and attributes of its own, and DaTEI renders an extended TEI as it renders any other; an element TEI P5 does not define becomes `tei-{name}` and has mixed content unless the Configuration says otherwise. Nor is DaTEI bound to TEI: nothing in loading or rendering requires a TEI file, so any well-formed XML loads and renders as encoded, and TEI P5 contributes only defaults, keyed to element names, which the Configuration can override. The TEI rules DaTEI relies on are in `docs/src/datei/tei.md`. Enforcement: `datei-core`'s `foreign_namespace_emits_tei_x_prefix_and_data_ns` and `an_element_tei_does_not_define_is_mixed`; review for the rest.
- **DaTEI renders, it does not interpret.** Nothing is dropped: every element becomes a custom element (`tei-{name}`, `tei-x-{name}` outside TEI's namespace) and every attribute is carried over verbatim as `data-{name}`, so everything the encoding states reaches the page. Nothing is interpreted: DaTEI is a configurable printer, in the manner of a band report printer, not an implementation of TEI's processing model. What an element or attribute means for the rendering is the project's, stated in its Configuration, which can address every element and attribute (for example a selector on `data-force`); DaTEI gives no element or attribute (`@join`, `@force`, `@rend`, …) a fixed effect beyond defaults the Configuration can override. Each edition defines its own TEI customisation and meanings, and its encoding may target a specific rendering, or the effect it had in a specific presentation environment; neither TEI nor an ODD is a strict contract, so encodings are not consistent across projects and DaTEI cannot know in advance what it receives: what an edition encodes is not necessarily what it wants to see. Enforcement: `datei-server`'s `render_full_file_via_per_file_chunk_emits_tei_and_data_attrs` for carrying over; review for the rest.
- **Source-driven defaults are overridable.** What an edition's TEI signals sets a default (an element's content model, from TEI's element specifications; `xml:space`), and the Configuration can always override it (`content_model` classes, `honour_xml_space`): the encoding is not trusted to be right. Enforcement: `datei-store-build`'s `a_content_model_override_replaces_the_tables` and `with_the_switch_off_xml_space_is_an_ordinary_attribute` for whitespace; review for the rest.
- **Features are generic.** A feature of DaTEI holds for any edition's TEI, extended or not, at any scale, the premise of `docs/src/datei/corpus-shape.md`. A need of one edition is met in that edition's Configuration, or it is not a feature of DaTEI. Enforcement: review.
- **A defect reproduces with correct TEI and the default configuration.** For every topic, a report is a DaTEI defect only when it reproduces with correctly encoded TEI and the **Default configuration**, and only then does DaTEI's code change for it (`docs/src/datei/judging-a-report.md`). An encoding that departs from TEI, and configuration written to work around it, are the edition's. An expected row of a golden test that pins a commitment (such as `whitespace_follows_tei`) is part of that commitment: changing it changes the commitment, which is DaTEI's owners' decision, not a test fix. Enforcement: `whitespace_follows_tei` for whitespace; review for the rest.
- **Whitespace follows TEI.** Load spaces an edition by TEI P5's whitespace model (§1.3.1.1.6), with the content model deciding mixed or element-only. An edition whose TEI puts whitespace where it means none (indentation inside mixed content) renders and indexes that whitespace, and is judged by "A defect reproduces with correct TEI and the default configuration"; overrides stay supported for the spacing an edition intends. What the default configuration leaves unset for whitespace is listed in `docs/src/datei/judging-a-report.md`, "The procedure", step 3. Enforcement: `datei-store-build`'s `whitespace_follows_tei`, which pins the load-time spacing of correctly encoded TEI under the default configuration; review for the rest.

## Example dialogue

> **Dev:** "Building a project's SQLite takes a while. Do we commit it so it need not be built?"
> **Domain expert:** "No. It is a **Read model**: the **Rebuild** produces it at activation from what the port serves plus the **Configuration**, and losing it loses nothing. A committed copy would be a second feed, which ADR-0008 rules out."

> **Dev:** "Someone re-uploaded a TEI file in the VRE, and it has a new internal name. Does the **File layout** need regenerating?"
> **Domain expert:** "No. The layout names the file by its **Logical path**, and the **File mapping** names the VRE resource by IRI, which did not change. The bridge writes the new **Stored name** into `media`'s **File manifest**, and `media`'s adapter finds the file under it. DaTEI asks by **Logical path** and sees no difference; the new bytes reach its **Read model** when the project is next built."

> **Dev:** "A search snippet reads `orðum : „ Ave`, with a space before the colon and after the quotation mark. Should the snippet code drop those spaces?"
> **Domain expert:** "First look at the file. Each `<pc>` stands on its own line inside `<p>`, and under TEI that line break between two elements of mixed content is a space, so the reading text has it too. The edition re-encodes the punctuation next to its word; report only what still fails with correctly encoded TEI and the default configuration."

## Flagged ambiguities

- **Archived data versus authored content** (2026-09-29; resolved 2026-10-13, ADR-0012). Everything the Rebuild consumes is deposited, whoever authored it: Driving files, Tables of contents and the Configuration included. Nothing the Rebuild reads is authored beside the code.
- **How the Configuration reaches DaTEI** (2026-09-29; resolved 2026-10-13, ADR-0012). The TOML is deposited and arrives through the port. Until the archive exists, it is one of the VRE bridge's shipped inputs, with the File layout and File mapping, and the bridge writes it into `media`'s stand-in directory.
- **"ready"**: the **Ready token** says the bridge has written a project completely; the Project state *ready* says its Read model is built and serving. Resolution: say Ready token for the first, and "ready" only for the Project state.
- **"file name"** can mean a file's Logical path, its Stored name, or its original name in the VRE. Resolution: say Logical path or Stored name; DaTEI never uses original names, which the VRE keeps as base names only and which are not unique.
- **"ingest"**: the Archive Area owns the word. Resolution: **Rebuild** in all prose; "load" for turning TEI into rows.
- **"asset"**: this repository avoids the word (see `vitrinli/CONTEXT.md`). Resolution: say Edition file, ODD, Project CSS, or "public assets" for static web files.
- **"project"**: a DaTEI project is the contract Project by Shortcode, never a directory or a slug. Resolution: say "DaTEI project" only for the presented unit; the identifier is the Shortcode.
- **`<cpe-{name}>`** names the sibling capability. Resolution: DaTEI renders a TEI element as `<tei-{name}>` and names its own classes `datei-{group}`.
