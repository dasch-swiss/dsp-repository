# Registers

A **register** is a TEI file that holds a project's entities — persons,
places, works — each an element with an `xml:id`. Texts point at them:
a letter's `persName ref="#FOLLEN"`. Editions often repeat an entity
inside the text that mentions it (a letter's `particDesc/person
xml:id="FOLLEN"`); such an element is a **local copy** of the register
entity with the same id.

## The declaration

The project declares its registers in its configuration document:

```toml
[[project.registers]]
file = "data/Verzeichnisse/Personen.xml"
view = "personen"
copies = [{ element = "person", within = "particDesc" }]
```

- `file` — the register's `source_files.original_path`, byte-exact.
- `view` — the view that shows the register's entities.
- `copies` — the kinds of element that are local copies of its entities
  in other files: an element name, and with `within` only below an
  ancestor of that name.

Stored as JSON under `project_meta.registers_json`. Applying the
configuration (the Rebuild's second step) refuses a register without a
file, a file declared twice, a view the document does not define, and a
copy without an element; the project's build then fails. Pointer edges are
resolved after the configuration is applied, so the declaration governs
every edge of the read model.

## Resolution

A same-document pointer `#ID` resolves in its own file first. When its
own file holds no element with that id, the id is looked up in every
declared register file that is a registered TEI file of the project
(`datei_store::ir::resolve`, step C):

| The registers hold the id | Edge |
|---|---|
| once | resolved, `resolved_by = "register"` |
| never | unresolved, `no_xml_id` |
| more than once — in two registers, or twice in one | unresolved, `ambiguous_register` |

A pointer with several tokens is one edge per token, each resolved on
its own.

## Entities and occurrences

`datei_store::ir::registers::Registers` reads the registers and their files once for a
run of lookups; `Registers::entity_of` names the register entity a node
stands for:

- an element with an `xml:id` in a register file is itself the entity;
- an element of a declared copy kind in another file, carrying an
  `xml:id`, stands for the register element with that id;
- an id the registers hold more than once identifies no entity.

`ir::registers::occurrences_of` lists the occurrences of several
entities at once: the source elements of every resolved pointer whose
target is the entity or a local copy of it, in file and document order.
Index pages list and place them (see [`indexes.md`](indexes.md)). A copy's content is never
read: the copy is identified by its id alone.

## Links

A view names in `links.entities` the elements whose pointer renders as a
link to its register entity: the entity's unit in the register's `view`,
landing on the entity. See [`viewer.md`](viewer.md), "The render
contract". A reference link (`links.references`) on the same element replaces
the entity link.

## The report

`datei_store::ir::registers::report` counts, per register, whether its
file is a registered TEI file of the project, how many of its elements
carry an `xml:id`, and how its local copies resolve — matched, with an id
no register holds, or with an ambiguous id — and then the number of
pointers left unresolved as `ambiguous_register`. Nothing in this
repository prints it; the Configurator (dsp-incubator) does, when it
applies a configuration.
