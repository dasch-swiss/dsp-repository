# Access Area

The consumer side of the Trusted Repository, OAIS Access: the services that produce Dissemination Information Packages for Consumers. Two services are mounted by the area's composition root `access-server`: the Discovery and Presentation Environment, DPE (`dpe-core`, `dpe-api-oai`, `dpe-web`, `dpe-server`; not yet in code: `dpe-store`, which answers DaTEI's `ProjectNames` port, DEV-7574), which serves published project metadata as HTML, as JSON and over OAI-PMH, and the Configurable Presentation Environment, CPE, under its base. `sync`, a capability without a screen, exists at its minimum: `sync-store`, serving CPE's archive projection port from a committed snapshot of 0803 (see [`sync/CONTEXT.md`](sync/CONTEXT.md)); its role as the single writer of the archive projection in Chischtli, which DPE will read through its ports, is designed but not built. `media`, the Access bucket's only consumer, exists at its minimum too: `media-store`, serving CPE's bytes port from a committed stand-in directory that holds Incunabula's configuration, curation and narrative (see [`media/CONTEXT.md`](media/CONTEXT.md)); its archive-made Service Files via the Vitrinli library and its request-time routes are designed but not built (ADR-0012), and it implements DaTEI's port beside CPE's. Not yet in code: `media`'s adapter of DaTEI's port (DEV-7574). Designed but not built as further capabilities of this area's modulith: `profile` (per-user settings in its own graphs), the SPARQL endpoint and the admin view — see the root `CONTEXT.md`, `chischtli/CONTEXT.md` and `vitrinli/CONTEXT.md`. CPE is the second capability: its eight crates, Incunabula's project folder and its shared static files are here, and `access-server` serves it under its base, see [`cpe/CONTEXT.md`](cpe/CONTEXT.md). DaTEI, the third, presents TEI digital editions: its crates, its two ports (`DateiFiles` against `media`, `ProjectNames` against DPE) and its mount under `/datei` are decided (ADR-0009), see [`datei/CONTEXT.md`](datei/CONTEXT.md). Not yet in code: DaTEI's crates and its mount; its engine and presenter are in `dsp-incubator/da-tei` (DEV-7549, DEV-7574). Until Spycherli publishes, the committed Corpus on disk stands in for the snapshot `sync` will one day receive, and DPE reads it directly. Contract terms — Project, Shortcode, Person, Organization, Multilingual, Placeholder, Temporal coverage, Record — are defined once in the root [`CONTEXT.md`](../../CONTEXT.md) `## Shared` and only used here.

## Language

### Services

**DPE**:
The Discovery and Presentation Environment: the public, unauthenticated, read-only hypermedia server for discovering and reading project metadata.
_Avoid_: Discovery and Presentation Platform, the repository (DPE is one window onto it), the frontend.

**CPE**:
The Configurable Presentation Environment: the hypermedia server for project-specific presentations over the same data, configured per project. Its two ports, onto the archive projection and for bytes (`cpe-ports`), its domain crate (`cpe-core`: the config language, its validation and the IR), its component library (`cpe-components`, with its stylesheets), an interim image viewer (`cpe-image-viewer`), its read-side store (`cpe-store`), the builder that fills it (`cpe-store-build`), its page assembly (`cpe-web`) and its host crate (`cpe-server`: the configuration, the routes and the activation that builds each project's store from the ports) are here, with Incunabula's project folder and CPE's shared static files; `access-server` mounts it under its base (`CPE_BASE`, `/cpe`) and activates it over `sync-store`'s adapter of the first and `media-store`'s of the second. Its own vocabulary is in [`cpe/CONTEXT.md`](cpe/CONTEXT.md).
_Avoid_: custom frontend, project website.

**DaTEI**:
The Access Area's third capability: the hypermedia server presenting TEI-based digital editions, one per project, from a read model rebuilt from the project's archived files, its deposited configuration among them; used instead of a CPE presentation where an edition project wants a custom one. Its crates, from `datei-ports` to `datei-server`, its ports `DateiFiles`, which `media-store` implements, and `ProjectNames`, which DPE answers through `dpe-store`, and its activation in the background are decided in ADR-0009; `access-server` mounts it under its base (`DATEI_BASE`, `/datei`). Not yet in code: its web and server crates, the adapters and the mount (DEV-7549, DEV-7574). Its own vocabulary is in [`datei/CONTEXT.md`](datei/CONTEXT.md).
_Avoid_: TEI viewer (one role), da-tei (the incubator's configurator binary), DaTei / Datei.

**DIP shape**:
The form a Dissemination Information Package takes for one kind of Consumer request — rendered HTML, JSON, OAI-PMH XML, IIIF tiles, a byte download; each Access-Area service produces one or more of them.

**Landing page**:
The page a persistent identifier (an ARK) resolves to — today `/dpe/projects/{shortcode}` — and therefore the page a FAIR assessor or harvester reads: it embeds its metadata in the served HTML (schema.org JSON-LD, Dublin Core `<meta>`), carries FAIR Signposting `Link` headers, and links each machine-readable representation at its own URL (ADR-0005).
_Avoid_: detail page, project page (fine informally, but the obligations attach to being the resolution target, not to the content).

**Machine-readable representation**:
A standards-shaped rendering of a Landing page's metadata at its own URL beside the page — JSON-LD, DataCite JSON, Turtle if it earns its place — advertised by `describedby` and answering with `rel="describes"`; the only negotiation is a `303` from the Landing page on `Accept` (ADR-0005).
_Avoid_: API response (the JSON API under `/dpe/api/v2` is DPE's own shape, not a standard's), content negotiation (the page itself never renders differently).

**Hidden project**:
A project whose Shortcode is in `ACCESS_HIDDEN_PROJECTS`, the list `access-server` reads once, upper-cases and validates, and hands to every capability that presents projects: CPE and DaTEI; not DPE, whose metadata record is public by design. Each such capability keeps four obligations for it: every response under the project's prefix carries `X-Robots-Tag: noindex, nofollow` (except the 503 a capability answers before it knows its projects, which no crawler indexes); every HTML document rendered from the loaded project carries `<meta name="robots" content="noindex, nofollow">`; no overview the capability renders lists it; and it otherwise answers exactly as a project that is not hidden. A hidden project that is an Unknown project answers as any Unknown project, with no `X-Robots-Tag`, so nothing tells it from a path that names no project. It is a search-index signal, not access control: anyone with the link reaches it, crawlers that follow only `robots.txt` (AI-training crawlers among them) are not addressed, images served from the IIIF host carry no header, and DPE's metadata record for the same Shortcode stays public; trace spans still carry the project's path to the trace backend, which is internal. No public page should link to it, since a link lets crawlers learn the URL even when they do not index it. CPE keeps the obligations; DaTEI is held to them (see [`datei/CONTEXT.md`](datei/CONTEXT.md)). Not yet in code: `datei-server`, which keeps them (DEV-7549).
_Avoid_: private, unlisted, unpublished, embargoed (each suggests access control, which ADR-0013's decision function owns).

**Unknown project**:
A shortcode under a presenting capability's prefix that the capability does not present on this deployment. It is not there: every path under its prefix answers the capability's not-found, 404, exactly as a path that names no project, no overview lists it, and a hidden one carries no `X-Robots-Tag` (*Hidden project*). For CPE, it is a project CPE has a folder for that is not Released on this deployment: `sync` holds no Ready token for its shortcode while the location it reads holds projects (`ProjectStatus::Unknown` in `cpe-server`), and it is logged at info level. Not `UnknownProject`, the archive projection port's refusal, which a lost location produces too and which then makes the project failed (503); not an unknown path; and not a project that has a token and fails, which is unavailable (see [`cpe/CONTEXT.md`](cpe/CONTEXT.md)). For DaTEI, it is a shortcode `projects()` did not list when DaTEI asked its port for projects: no Ready token, or no `datei.toml` in the current generation. One that appears later stays Unknown until DaTEI next asks. Its 404 carries `Cache-Control: no-store`. Not a project that is listed and fails, which answers 503 (see [`datei/CONTEXT.md`](datei/CONTEXT.md), *Project state*). Not yet in code: DaTEI's Unknown project (DEV-7549).
_Avoid_: unpublished, unreleased project (as the status's name), missing project.

**Released**:
A project is released on a deployment when its shortcode is on that deployment's VRE bridge allowlist (`EDITOR_VRE_BRIDGE_ALLOWLIST`, set in ops-deploy): the bridge then writes its data and Ready tokens there, and CPE serves it. On a deployment that does not release it, the project is an Unknown project. Nothing in a project's files marks it released.
_Avoid_: published, unpublished, live.

### What DPE serves

**View model**:
`dpe_core::Project`, DPE's rendering-oriented projection of a contract Project; its conversions from and to `ProjectRaw` are lossy on `url` and `clusters`, which is why no other area may use it.
_Avoid_: calling it "the Project" without qualification (see the root Flagged ambiguities).

**Corpus**:
The committed published data under `areas/access/dpe/server/data/`: `projects/`, `persons/`, `organizations/`, `clusters/`, `records/`, plus the two lookup tables (`chronontology-periods.json`, `temporal-coverage-enrichment.json`). DPE owns it; the editor reads an image-baked copy. In code, `dpe_core::Corpus` is the in-memory value that loads it: one per process, built from `DpeConfig` and handed to handlers and views.
_Avoid_: database (there is none), the data directory (that is the deployment knob `DPE_DATA_DIR`, not the concept).

**Cluster**:
A named grouping of projects with its own membership list and description, defined in `clusters/*.json` and exposed as the OAI set `cluster:{id}`.
_Avoid_: collection (a different, flatter grouping), category, theme.

**Collection**:
A grouping a project belongs to by carrying its id (`collection_ids`, resolved to `CollectionRef`); unlike a Cluster it owns no member list.
_Avoid_: dataset (the retired v1 word), cluster.

**Cover image**:
The optional `<shortcode>.webp` under `public/assets/images/`, whose filename is the lookup key, matched case-sensitively; absent, the page renders a placeholder and emits no `<img>`.
_Avoid_: thumbnail, hero image.

**Contributor**:
A Person or Organization named by a project's `Attribution`, resolved through `ContributorLookup`; `is_organization_id` tells the two kinds apart.
_Avoid_: agent, author (one role among several).

**Pid**:
The ARK persistent identifier of a project or record (`RecordPid`, `ARK_PATH_PREFIX`), distinct from the internal `id` and from the Shortcode, and from a resource's **Data ARK** (`cpe_ports::DataArk`, [`cpe/CONTEXT.md`](cpe/CONTEXT.md)).
_Avoid_: DOI, permalink, URL (a Pid resolves to one); Pid for a resource's data ARK.

### Presentation and protocol

**Tab**:
One of the three views of a project page — `overview`, `publications`, `contributors` (`VALID_TABS`) — rendered as the `#project-tabs` morph root by the same function for the full page and the SSE fragment.

**Fragment**:
A Datastar SSE response carrying a server-rendered piece of a page (`PatchElements`, optionally `ExecuteScript`), served from a deeper route than the page it patches (`/projects/{id}/tab/{tab}`).
_Avoid_: partial (a Maud helper function is a partial; a fragment is what goes over the wire), component.

**Page** (pagination):
`dpe_core::models::Page`, the paging state of a project list.
_Avoid_: confusing with a rendered HTML page in `dpe-web`.

**OAI set**:
An OAI-PMH selective-harvesting group, either `project:{shortcode}` or `cluster:{id}`.

**Metadata prefix**:
The OAI-PMH output format of a record: `oai_dc` or `oai_datacite`.

**Resumption token**:
The OAI-PMH continuation handle for a paged list response.

**Record dump**:
One `records/<shortcode>-records.json` file of contract Records fetched from DSP-API for a project (three today).

## Relationships

- **DPE** renders one **View model** per contract **Project** and serves it in three **DIP shapes**: HTML (pages and **Fragments**), JSON (`/dpe/api/v2`), OAI-PMH (`/dpe/oai`).
- A **Project** belongs to zero or more **Clusters** and zero or more **Collections**; a **Cluster** lists its members, a **Collection** is referenced from the project.
- A **Project** has zero or one **Cover image**, keyed by its Shortcode.
- A **Project** names zero or more **Contributors**; each resolves to exactly one Person or Organization.
- A **Project** and a **Cluster** each define one **OAI set**; a **Record dump** holds the Records of exactly one **Project**.
- A project page has exactly three **Tabs**; each tab switch is one **Fragment**.

## Example dialogue

> **Dev:** "The editor needs the **Cluster** memberships. Can it use DPE's **View model**?"
> **Domain expert:** "No. The **View model** drops `clusters` on the way back to `ProjectRaw`, and the editor must write every member it does not manage unchanged. The editor reads `ProjectRaw` from the **Corpus** snapshot and never touches `dpe_core::Project`."

> **Dev:** "A new project's **Cover image** is not showing."
> **Domain expert:** "Check the filename against the Shortcode character for character — `081b.webp` does not serve `081B` — and remember the scan runs once per process, so a file added while the server runs is invisible until restart."

> **Dev:** "Is a **Tab** switch a separate page?"
> **Domain expert:** "It is a **Fragment**: the server returns the whole `#project-tabs` region — tab bar and panel — and pushes the bookmarkable URL. Without JavaScript the same link loads the full page with `?tab=`; both paths render through one function, so they cannot drift."

## Flagged ambiguities

- **"Record"**: the contract's `Record`, DPE's `OaiRecord` (an OAI-PMH item wrapping a Project or a Record), the OAI-PMH protocol's record, and the `records/` **Record dump** directory. Resolution: qualify every use outside the contract; see the root `CONTEXT.md`.
- **"Project"**: `ProjectRaw` vs the **View model** vs the JSON file vs the OAI set `project:{shortcode}`. Resolution: "View model" for `dpe_core::Project`; "project file" for the JSON; "project set" for OAI.
- **"Page"**: pagination state vs a rendered HTML page. Resolution: say "pagination" for the former.
- **"Cluster" vs "Collection"**: both group projects; the difference is who owns the membership. Resolution: as defined above; never use one for the other.
- **"Placeholder"** is also what a missing **Cover image** renders as. Resolution: the contract term is the `MISSING` / `CALCULATED` sentinel; say "placeholder image" for the visual.
