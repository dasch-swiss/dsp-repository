# Workflows — chaining commands to get real work done

`dsp-cli` has no session state and no piping primitives. Each command stands
alone: you run one, read its output, pull an identifier out of it, and use that
identifier in the next command. *You* (or the agent) are the glue between
commands — that is deliberate (see `dsp docs dsp-cli`, principle 3).

This topic is a set of playbooks for the common tasks. Each shows the chain and
the identifier you carry from one step to the next.

In every example, `-s <server>` selects the server (or set `DSP_SERVER` / a
`.env` file once — see `dsp docs connecting`). The `-p`/`--project` value can be a
shortcode, shortname, or IRI (see `dsp docs identifiers`).

## Explore an unfamiliar project, top to bottom

The core discovery loop — from "which projects exist?" down to "what fields does
this resource-type have?":

```
# 1. Find the project. --filter narrows the list client-side.
dsp vre project list -s prod --filter incunabula
#    → note the shortcode/shortname from the output, e.g. `incunabula` (0803)

# 2. Get the project overview, including its data-models.
dsp vre project describe -s prod -p incunabula
#    → note the data-model names listed, e.g. `incunabula`

# 3. List the resource-types in a data-model.
dsp vre resource-type list -s prod -p incunabula --data-model incunabula
#    → note a resource-type name, e.g. `page`

# 4. Describe the resource-type: its full field list.
dsp vre resource-type describe -s prod -p incunabula \
    --data-model incunabula --resource-type page
```

Step 4 answers "what does this data-model look like?" — the question dsp-cli was
built to answer in one call. Add `--include-builtins` at steps 3–4 to also see the
platform fields every resource inherits.

Add `--count` at steps 3–4 to also fetch instance counts per resource-type (one
extra HTTP call) — counts are non-deleted but not permission-filtered, so a
disclosure note is always shown alongside them.

## Find a resource by its label

`resource list --filter` asks the server's label search, so it finds matches
among all resources of the type, not only the first page:

```
dsp vre resource list -s prod -p h-steiner --resource-type ContactSheet --filter 0101a_001
#    → note the resource IRI, then `dsp vre resource describe --resource <IRI>`
```

The search matches words, not substrings. The label is split at spaces, and
punctuation stays part of a word. Every word of `--filter` must equal a word
of the label, and the last one may be its beginning, so `0101a` finds
`0101a_001` but `a_001` does not. Case and diacritics are ignored, and the
term needs at least three characters. Matches include resource-types that
inherit from the given one. `--page` and `--all` page through the matches;
`--order-by` cannot be combined with `--filter`.

## See how a data-model hangs together

When you care about the *relationships* between resource-types rather than one
type's fields:

```
dsp vre data-model structure -s prod -p beol --data-model beol
```

This emits a flat list of `link` relations (which resource-type points at which,
via which field) and `inherits` relations (superclass edges). Cross-data-model
targets are tagged `[to <dm>]`.

## Find what links to a given resource-type

There's no dedicated search; compose `structure` with a structured format and a
standard filter:

```
dsp vre data-model structure -s prod -p beol --data-model beol --csv \
  | grep ',person,'        # rows whose target is `person`
```

Use `-l` (lines) or `--csv`/`--tsv` whenever you intend to pipe into `grep`,
`cut`, or a spreadsheet — see `dsp docs output`.

## Archive a project (download a dump)

The one v1 command that needs authentication and writes a file:

```
dsp auth login -i -s prod                       # once; asks for user and password
dsp vre project dump -s prod --project 0803     # writes ./0803-<timestamp>.zip
```

Re-running the same `dump` command is idempotent — it adopts the project's in-progress
or completed dump if that has the assets and the admin data you ask for or leave out,
and creates one otherwise. `--replace` always creates a fresh one, and `--delete`
removes all finished dumps of the project, whoever created them. The server generates **one dump at a time
across all projects**; while it does, a new dump ends with a conflict: try again later.
See `dsp vre project dump --help` for `--skip-assets` and `--output`.

A dump leaves out **admin data**: the project record, groups and permissions, and
the project's users with their names, email addresses and password hashes. Importing
the dump into another DSP server needs that data; ask for it with `--include-admin`,
and treat the file as personal data:

```
dsp vre project dump -s prod --project 0803 --include-admin
```

- Older servers hold **one dump for all projects together**. There, `dump` refuses if
  the existing dump is another project's, has admin data you did not ask for, or lacks
  admin data you did ask for; the message says how to replace it. `--delete` has to ask
  such a server for a dump to find out whether one exists, and may thereby create one.
  They do not report whether a dump has assets, so check that yourself or use `--replace`.
- Some of them cannot leave admin data out. Without `--include-admin`, `dump` then
  warns on stderr and still downloads the file, which contains personal data.
- With `-j`, `data.includes_admin` says whether the file holds admin data. It is
  `false` only when the server confirms that. In `csv`, `tsv` and `lines`, ask for it
  with `--columns path,includes_admin`.

## Ask a question the curated commands don't answer

When you need something no `list`/`describe`/`structure` command surfaces —
"which resources reference this deleted list node", "how many values of type X
exist across all projects" — drop to a raw SPARQL query against the server's
own triplestore:

```
dsp vre sparql query -s prod --query 'SELECT ?s WHERE { GRAPH <…> { ?s a <…> } } LIMIT 20'
```

This is the one command that does not follow the pattern below — no
`--format`, no curated model, the store's own response relayed verbatim. See
`dsp docs sparql`.

## The pattern behind all of these

1. Run a `list` to find an identifier.
2. Run a `describe` (or `structure`) using that identifier.
3. Repeat one level deeper, carrying the new identifier.

Prefer prose output while exploring (it includes next-step hints); switch to a
structured format (`-j`, `--csv`, `--tsv`, `-l`) the moment you want to pipe.

See also: `dsp docs identifiers`, `dsp docs output`, `dsp docs concepts`, `dsp
docs sparql`.
