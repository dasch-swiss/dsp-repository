# media

The Access Area's `media` capability: the Access bucket's only consumer, as `sync` is the projection stream's, and
the implementer of the bytes ports through which a sibling capability reads a project's deposited files at build
time (ADR-0012). It exists so far at its minimum, the crate `media-store` in `store/`, which serves CPE's bytes
port and DaTEI's port from a **Stand-in directory**. `access-server` constructs both adapters over the directory
`MEDIA_DATA_DIR` names (default `areas/access/media/data`; an empty value is unset) and hands them to CPE's and
DaTEI's activations; a directory that does not exist is logged when the binary starts, and every CPE project then
fails to load and answers 503, while DaTEI lists no project (`LiveDateiFiles`, below). The terms of CPE's port (Bytes port, Curation) are in [`../cpe/CONTEXT.md`](../cpe/CONTEXT.md), the media
engine's (Media capability, Access bucket, Byte source, Authorisation check) in
[`../../../vitrinli/CONTEXT.md`](../../../vitrinli/CONTEXT.md), the Access Area's in
[`../CONTEXT.md`](../CONTEXT.md), the contract terms (Project, Shortcode) and the file vocabulary (Service File)
in the root [`CONTEXT.md`](../../../CONTEXT.md) `## Shared`, with the Generation and the Ready token.

## Language

**Stand-in directory**:
The directory that stands in for the Access bucket until the archive publishes to it, laid out as the VRE bridge
writes its `media` subtree (`areas/deposit/ADR-0005`, ADR-0012): one directory per project, named by its shortcode,
holding the project's Ready token `.ready` and one directory per Generation, `<shortcode>/<generation>/`, which holds
the files under their names. On a server it is the `media` subtree the directory `MEDIA_DATA_DIR` names, and the
VRE bridge is its only writer: each generation holds the text files from the VRE under their Stored names, the File
manifest that maps each Logical path of a DaTEI project to its Stored name and names the VRE resource each came
from, or none for a shipped input (`media`'s, with the terms in [`../datei/CONTEXT.md`](../datei/CONTEXT.md)), the
files the bridge's shipped inputs hold for the project under their paths (for DaTEI, `datei.toml`,
`file-layout.xml`, the file mapping and the image maps and image tables it maps) and
`access-rights.json`, the rights of its files. The
shipped inputs are the one authoritative copy of the files the VRE does not hold. The File manifest, the Ready
token and the shipped inputs record provenance. The committed `data/` is a test fixture in the same layout, which
the tests and a run from the checkout read and `access-server`'s image cannot carry (its filegroup is
`testonly`): `0803/.ready`, hand-written, and the generation
`0803/20261007T000000Z-00000000/` holding Incunabula's `config.kdl`, `curation.csv` and
`narrative/<name>.<lang>.md`, text only, in plain git. Those files are a copy of the VRE bridge's shipped inputs of
0803, `areas/deposit/vre-bridge/inputs/0803/`, the authoritative copy, whose `PROVENANCE` records where each came
from; `just check-stand-in-fixture` fails while the generation differs from them by a byte or a file.
_Avoid_: the bucket (the stand-in is not it), project folder (CPE's, which holds code and the documents about
the data), committed snapshot (`sync`'s file in a generation is its Interim snapshot).

**Known project by token**:
A project whose Ready token exists in the stand-in directory. `media` knows no other list of projects: a project
directory without a token is `UnknownProject`, whatever it holds. A token that cannot be read or parsed, or one
naming a generation that is not a real directory, is `Unavailable`, never `UnknownProject`, so a broken project is
not taken for a removed one. Only files of the generation the token names are served; nothing beside it, the token
included.
_Avoid_: known by directory.

**Reserved name**:
A name in a generation that is not a project's deposited file: `.ready` (the token, outside every generation and
refused by `is_file_name` as dot-named), `access-rights.json` and `file-manifest.json`, both written by the VRE
bridge into a generation. A shipped input of either name is a configuration error of the bridge. `LiveDepositedFiles`
serves either like any other name, so a project's configuration must not name them (**review**). `LiveDateiFiles` also refuses
`datei.toml` and `file-layout.xml`, in any case, as a DaTEI project's Stored name. A Reserved
name constrains the names in a generation, never a DaTEI Logical path.
_Avoid_: hidden file.

**Stored name**:
The name under which a generation holds one of a DaTEI project's files, as the VRE bridge wrote it: a VRE
resource's internal name, flat, or a shipped input's path; defined in `areas/access/datei/CONTEXT.md`. Only
`media` maps a Logical path to it.
_Avoid_: file name, original file name.

**File manifest**:
`file-manifest.json` in a generation, written by the VRE bridge: each Logical path of a DaTEI project to its
Stored name, or to an IIIF reference for an image, with the IRI of the VRE resource it came from or none for a
shipped input; defined in `areas/access/datei/CONTEXT.md`. `LiveDateiFiles` reads it; DaTEI does not.
_Avoid_: File layout, File mapping (DaTEI's and the bridge's).

**`LiveDepositedFiles`**:
`media-store`'s adapter for CPE's bytes port, `cpe_ports::DepositedFiles`. Each call reads the project's Ready
token through `shared_stand_in::read_token`, then `<dir>/<shortcode>/<generation>/<name>` whole, and holds nothing
between calls. A caller's string reaches the file system only once `shared_names::is_shortcode` and
`shared_names::is_file_name` accept it: a refused shortcode, or a project without a token, is `UnknownProject`; a
refused name, or one that names no regular file, is `UnknownFile`. No component at or below the generation
directory may be a symbolic link, checked segment by segment without following one: a linked generation directory
is `Unavailable`, a linked directory or file of the name `UnknownFile`. A linked project directory or token is
refused by the token's reader, and is `Unavailable` too. Any other failure, a directory under the file's name or one
the process may not search included, is `Unavailable`, whose source names the path and is logged, never served.
The window between that check and the read is accepted, since only the stand-in's one writer, the VRE bridge,
writes it; nothing a reader does may write there or rely on file notifications, since the subtree may be NFS.
_Avoid_: the media port (CPE declares the port; `media` implements it), cache (it holds nothing between calls),
`FakeDepositedFiles` (CPE's in-memory adapter for its own tests).

**`LiveDateiFiles`**:
`media-store`'s adapter for DaTEI's port, `datei_ports::DateiFiles`, over the same Stand-in directory.
`projects()` lists the projects `shared_stand_in::known_projects` returns whose token's generation holds a regular
`datei.toml`; a directory that does not exist lists none, and a project whose token cannot be read, whose token
names no real directory, or whose `datei.toml` cannot be looked at, is logged and left out. `project(shortcode)` resolves the project's generation with `read_token` and `generation_dir` once,
reads its `file-manifest.json` once, and returns a file source pinned to both, which reads only below that
generation, so the generation does not change under a Rebuild while the bridge replaces it: DaTEI has no
provenance comparison as CPE has. A project without a token is `UnknownProject`. The file source's `layout()`
and `configuration()` read the generation's `file-layout.xml` and `datei.toml`. Its `file()` takes a Logical
path, maps it to its Stored name through the manifest, and reads `<dir>/<shortcode>/<generation>/<stored name>`
with `LiveDepositedFiles`' walk: no symbolic link at or below the generation, regular files only. A path the
manifest does not hold is `NotFound`, and an `iiif` entry where a file is expected `Unavailable`, each naming
the path. A manifest that is missing, does not parse, is of a format or version other than `file-manifest`,
version 1, has a key that is no Logical path, gives a key twice, gives a Stored name `is_file_name` refuses, a
Reserved name, `datei.toml` or `file-layout.xml` (in any case), gives one Stored name to keys of two resources, or to an
entry without IRI and any other key, or has an `iiif` entry without IRI, refuses the project; two keys of one resource share its Stored name, as the
bridge downloads it once, and an entry without IRI, a shipped input, shares its Stored name with none. No Logical path is reserved. DaTEI reads neither the
manifest nor a Stored name. No file size is capped. `subscribe` runs the Ready-token poll (root `CONTEXT.md`,
`## Shared`) over the subtree every `MEDIA_POLL_SECS`; a project is announced by its shortcode, and a directory
name that is no shortcode never is.
_Avoid_: DaTEI's media port (DaTEI declares the port; `media` implements it).

**Anonymous consumer**:
The principal a reader decides for until an authorisation mechanism exists (ADR-0012, ADR-0013). A bytes port
never decides for anyone: it serves every file it holds, in the target with the file's rights attached, and a
rebuild reads on no one's behalf. The reader decides at request time, at its own edge, with the shared decision
function over the rights it stored; in the interim it decides every request as the anonymous consumer.
No adapter refuses a file for want of a right, `LiveDepositedFiles` included: a port that pre-filters would
leave the reader nothing to enforce. Not yet in code: rights on the port, and the decision function; the stand-in
holds public files only, so serving every file serves no file the anonymous consumer may not see.
_Avoid_: public user, guest (a request's viewer; a bytes port has no request).

## What `media` does not do yet

- **Serve at request time.** It has no routes, so no asset (an image, a download) comes through it. CPE serves
  a project's `assets/` from the project folder until `media` has those routes; then they leave the folder
  (ADR-0012). An image is an IIIF URL, served by the IIIF server CPE's store names. DaTEI's images never come
  through `media`: the browser fetches them from the IIIF hosts their Image map names (ADR-0012).
- **Render or derive.** Vitrinli is not here, and the Access Area's `media` never derives: the archive already
  did (`vitrinli/CONTEXT.md`).
- **Announce change on CPE's bytes port.** `DepositedFiles` has no subscription, so `LiveDepositedFiles` announces
  nothing: a generation written under `MEDIA_DATA_DIR` reaches CPE when `sync` announces the project, which the
  bridge triggers by replacing the `sync` token after the `media` one. `LiveDepositedFiles` serves a project's
  provenance from its Ready token, equal to the `sync` token's when both subtrees hold the same generation. On
  DaTEI's port `media` announces (`LiveDateiFiles`) through its own Ready-token poll until the bucket exists,
  and a reader rebuilds the one project named and grows no endpoint of its own (ADR-0012). Not yet in code:
  DaTEI subscribes to nothing, so the poll does not start (DEV-8578).
- **Read the Access bucket.** The adapter that replaces `LiveDepositedFiles` there resolves a name without
  following a symbolic link (`openat2`, `cap-std`) rather than checking first.

`media-store` depends on `cpe-ports`, `datei-ports`, `shared-names` and `shared-stand-in` alone of this
repository's crates. Bazel `visibility` holds both sides: `media_store` is granted to the composition root
alone and a reader's tests use `media_store_for_tests`, which is `testonly`; and no `sync` or sibling target
but `cpe_ports` and `datei_ports` grants `media-store`.

A new consumer of `media` declares its own bytes port in its own ports crate, as DaTEI does with `datei-ports`,
and `media-store` implements it beside `LiveDepositedFiles`. `is_shortcode` and `is_file_name` live in
`shared-names` (ADR-0002), which `media-store`, `sync-store`, `cpe-ports` and `shared-stand-in` use; the VRE bridge is
granted it in `shared/names/BUILD.bazel`.
