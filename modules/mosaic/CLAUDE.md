# Mosaic - Claude Code Guidelines

Mosaic is the DaSCH design system. It has two crates:

- **`tiles`** (`mosaic-tiles`) — a reusable component library of **Maud** functions (`fn -> Markup`). Dependencies are just `maud` + `icondata`; no Leptos, no WASM.
- **`playground`** (`mosaic-playground`) — a plain **Axum + Maud** binary that showcases the tiles. No islands, no WASM, no `cargo-leptos`.

## Architecture

- Components are plain functions returning `maud::Markup` — server-rendered HTML, MPA-first.
- Each component lives in `tiles/src/components/` either as a directory (`mod.rs` + a co-located `.css`) or a single `.rs` file (e.g. `copy_button.rs`, `loading.rs`). Each is declared in `tiles/src/components/mod.rs` (a form input in `components/form/mod.rs`); `tiles/src/lib.rs` re-exports them all with one `pub use components::*;` and needs no edit.
- Variant enums derive `Clone, Copy, Default` and expose a `css_class()` that returns **complete literal class strings** (so Tailwind's content scan sees them). Multi-option tiles are builders: `name(content) -> NameBuilder` with chained setters (e.g. `.variant(…)`, `.size(…)`) and a `.build()`; each builder implements `Render` so it can be spliced into `html!` directly. Content and labels are `impl Render`, not bare `Markup` (see `docs/src/mosaic/component-api-conventions.md`).
- The tiles library has two sanctioned `PreEscaped` sites: the `IconData` SVG (`icondata`) and the leading newline the `textarea` control emits, which HTML parsers eat and which must therefore be written back. Both splice a constant; neither takes caller content.
- Interactivity, where needed, is CSS-only (e.g. `Tabs` uses hidden radio inputs) or a small inline handler (e.g. `copy_button`'s clipboard `onclick`).
- `combobox` is the one tile that emits Datastar attributes (`data-on:input__debounce.300ms`, `data-init`), because its results fragment is morphed in and `aria-expanded` and the status text must follow the morph; it has no Datastar crate dependency. Other tiles stay CSS-only.

## Adding a New Component

The `/add-mosaic-component` skill walks through this. In short:

1. Add `fn name(...) -> maud::Markup` in `tiles/src/components/<name>/mod.rs` (plus a co-located `<name>.css` if it needs component styles), and declare it with `pub mod <name>;` in `tiles/src/components/mod.rs` (a form input goes under `components/form/` and is declared in `components/form/mod.rs`).
2. If you added a CSS file, `@import` it into the barrel `tiles/src/components/components.css` — that one edit reaches every consuming Tailwind entry. Never add per-file imports to the entries themselves.
3. Add a hand-written showcase page `playground/src/showcase/<name>.rs` (component title + description + rendered examples), export it in `playground/src/showcase/mod.rs`, and register the route + sidebar nav entry in `playground/src/app.rs`.
4. Add unit tests rendering the component and asserting on its output.

## Build System (CSS)

- There is no `build.rs` CSS pipeline. Each component's CSS is self-contained (`@apply` on the design tokens, no DaisyUI) and lives next to its source.
- The consuming app's Tailwind entry `@import`s `tokens.css` + the `components/components.css` barrel (which pulls in every component stylesheet), then runs a single standalone Tailwind invocation.
- Playground stylesheet: `just css-mosaic` builds `//modules/mosaic/playground:css` and copies it to `playground/public/assets/app.css` (gitignored). Dev loop: `just watch-mosaic-playground` (Tailwind `--watch` + bacon restarting `mosaic_playground_dev` + browser live-reload via the `dev` feature).

## Testing and Verification

`bazel test //modules/mosaic/tiles/...` for tile unit tests; `just check` and `just test` for the whole repo.

The copy button's click handler is tested in a browser by `playground-e2e-tests/tests/copy-button.spec.ts`
(Playwright, against a playground already listening on port 3000; `npx playwright test` in that directory). No CI
job runs that suite.

## Design Tokens

- Brand colors and typography are defined via `@theme static` in `tiles/src/components/theme_provider/tokens.css` — the single token source.
- `tokens.css` is `@import`ed by every consuming Tailwind entry — DPE's `style/main.css`, the playground's `style/main.css`, and the editor's `areas/deposit/editor/style/main.css` — so all three pipelines share the same tokens. A change here must be checked against all of them.
- Tokens use OKLCH with 11-stop scales (50–950) per semantic color. Use semantic token classes (`primary-*`, `neutral-*`, `danger-*`, …) instead of hardcoded Tailwind colors (`blue-*`, `gray-*`, `red-*`).
- Warning only where the reader must act; a normal state uses Info or Secondary (alert and badge variants alike).
- `info` tokens reference `secondary` via `var()` — intentionally identical. The neutral scale is experimental and subject to design review.
- Consuming apps load fonts (Lora/Lato) themselves; the tiles library is font-loading-agnostic.

## Key Conventions

- Prefer CSS-only interactions where possible.
- Icons use the `icondata` crate for compile-time tree-shaking.
- Keep each component's CSS next to its Rust source.
- The theme provider is just `tokens.css`, not a Rust component.

## Formatting

Run `just fmt` at the end of your work. It runs `maudfmt` (which formats the contents of `maud::html!` macros — stock rustfmt does not) followed by the pinned nightly `rustfmt` for the surrounding Rust. `just check` verifies both.

Because tiles take content as `impl Render`, don't pass a non-trivial `html!` block directly as an argument (`card(html! { … })`) — `maudfmt` skips nested-as-argument blocks and `rustfmt` then mangles them. Bind the inner markup to a Rust `let` (`let body = html! { … }; card(body)`) or extract a `fn … -> Markup` helper. Trivial one-liners like `html! { (label) }` are fine inline.
