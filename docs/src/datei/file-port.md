# The file port

The engine reads a project's files only through a port, never from a
filesystem (`just check` runs `.github/scripts/check-datei-no-fs.sh`, ADR-0009).
The port, its errors and the logical path are `datei-ports`
(`areas/access/datei/ports/src/lib.rs`); the engine's side of it,
`ProjectFiles` and the layout, is `areas/access/datei/core/src/files/`.

## The ports

`DateiFiles` is what the Rebuild reads a project from. `media` implements it
(`areas/access/media/store/src/datei.rs`); DaTEI's tests use the fake in
`areas/access/datei/ports/fake/lib.rs`, whose contract check every adapter
must pass.

- `projects()` lists the projects whose current generation holds DaTEI's
  configuration (`datei.toml`), sorted. Nothing else lists a project.
- `project(shortcode)` gives a `FileSource` pinned to the generation current
  then: every file it serves comes from that generation, whatever refresh
  follows. A project with no current generation is `UnknownProject`.
- `subscribe(listener)` hands the adapter a `ChangeListener`, whose
  `changed(&Shortcode)` it calls for every project whose current generation
  appeared, changed or went from then on. `media` calls it from its Ready-token
  poll's thread, so the listener hands the shortcode off and returns. An
  announced shortcode may be one `projects()` does not list, or `project()` no
  longer knows: DaTEI asks the port again and withdraws a project that is gone
  ([`operations.md`](operations.md), *Following announcements*). The default
  announces nothing.

`FileSource` serves one project's files, each whole or refused:
`layout()` (the bytes of `file-layout.xml`), `configuration()` (the bytes of
`datei.toml`) and `file(path)` (an edition file by its logical path). The
project's own documents have their own methods, so no logical path is
reserved for them: an edition file may be called `file-layout.xml` or
`datei.toml`.

`ProjectNames` answers the name DaTEI shows for a project; DPE implements
it, and DaTEI shows the shortcode when there is none.

The traits are synchronous, `Send + Sync` and dyn-compatible: the
composition root hands them over as trait objects, and DaTEI calls them off
the async workers (activation runs on a blocking thread).

`PortError` says why a port served nothing:

| Variant | Meaning |
|---|---|
| `UnknownProject` | no project under this shortcode |
| `NotFound { path }` | the pinned generation holds no such file; `None` is the layout or the configuration |
| `Unavailable { path, source }` | the file may exist but could not be served; the source is the adapter's own error, which may carry a filesystem path, so it is logged, never rendered |

## Logical paths

A `LogicalPath` is a file's path relative to the edition's root, such as
`odd/tei.odd`: `/` separators, never empty, no leading `/`, no drive letter,
no `\`, no NUL, and no empty, `.` or `..` segment. It is compared
byte-exact (Unicode is not normalised, so NFC and NFD forms of one name are
two paths). `LogicalPath::new` is the only validation point.

## The layout and `ProjectFiles`

`ProjectFiles::open` reads the layout from a `FileSource` and parses it
(`FileLayout::parse`): a `listBibl type="file-layout"` in the TEI namespace,
one `bibl` per file with its role in `@type` (`edition`, `odd`, `css`,
`driving-file`, `toc`, `image-map`, `image-table`, `FileRole`) and,
optionally, its SHA-256. A layout
with no such list or two of them, a path listed twice, two paths that
differ only by ASCII case, or a path that leaves the root is refused
(`LayoutError`, naming the entry).

`ProjectFiles::read` serves only a file the layout lists (`NotInLayout`
otherwise). A hash the layout records is advisory: bytes that differ are
still returned, and a warning names the path and both hashes.
`read_text` also requires UTF-8.

## What the Rebuild reads

The Rebuild (`areas/access/datei/store-build/src/rebuild.rs`) reads the
configuration document first, then, through `ProjectFiles`:

1. every `edition`, `odd` and `css` file, in path order. Each edition file
   is loaded under the project's configuration; an ODD or CSS file is
   registered with its content hash, not loaded;
2. the driving files the views name, then the TOCs and the image maps the
   project names (`load_artefacts`), each of which must be listed with its
   role, and the image tables each image map's sources name, which must be
   listed as `image-table` ([`images.md`](images.md)).

## The ODD chain

`resolve_odd_chain` (`areas/access/datei/core/src/odd/parser.rs`) resolves
an ODD and the chain of ODDs its `schemaSpec/@source` names, through
`ProjectFiles`. A `@source` is percent-decoded, then resolved against the
including ODD's logical path. A `@source` that is a URL, is not a logical
path, leaves the root, is not in the layout, or names an ODD already on the
chain is skipped: the chain ends there, and an `OddWarning` names it. A
parent the layout lists that cannot be read fails the chain.

Each ODD's `elementSpec`s apply over its parent's: `delete` removes the
parent's spec, `replace` and `add` set it, and `change` puts the child's
models before the parent's (first match wins), or adds the spec when the
parent has none. `load_odd_models` resolves the chain of each listed ODD;
an ODD whose chain does not parse is logged and skipped, and the models are
merged into the processing model the edition files load under.

## Tests

The port and `ProjectFiles` in `areas/access/datei/core/tests/file_port.rs`;
the Rebuild through the fake port in
`areas/access/datei/store-build/tests/rebuild.rs`; activation in
`areas/access/datei/server/tests/activation.rs`.
