# Building with Bazel

Bazel builds and tests every crate, the stylesheets, the fuzz targets and the images (ADR-0001). Every `just` recipe and every CI job uses it: `check` runs `just check`, which ends with clippy over every target, and `test / ubuntu / stable` runs `just test`, then `just validate-cpe` and `just image-smoke`.

The pins are those of Sipi: Bazel in `.bazelversion`, the rulesets and the Rust version in `MODULE.bazel`. The C and C++ toolchain is hermetic (`llvm`, zero-sysroot): it fetches the macOS SDK itself and builds the Linux libc runtimes from source, so no Xcode and no host compiler is used for compiling.

## dsp-cli's Cargo manifest

`dsp-cli` publishes to crates.io, so `dsp-cli/Cargo.toml` and `dsp-cli/Cargo.lock` stay: a standalone manifest, the only one in the tree. Bazel does not read them. Its dependency list therefore exists twice, and a change to it is made on both sides:

- A dependency of `dsp-cli` added, removed or changed in `dsp-cli/Cargo.toml` is also changed in `MODULE.bazel` and in `dsp-cli/BUILD.bazel`, followed by `just repin`. To keep the published crate on the versions Bazel tests, move it in the crate's lock too: `cargo update -p <crate> --manifest-path dsp-cli/Cargo.toml`.
- A Dependabot security update bumps `dsp-cli/Cargo.lock` alone. Add the matching `just repin <crate>` to its branch, or close it and make the bump by hand.

CI's `check / publish-dry-run / stable` runs `cargo publish --dry-run --locked` and `cargo test --locked` against that manifest: a feature missing from it, such as `serde_json`'s `preserve_order`, still compiles, and only the tests notice. Version drift between the two locks within semver ranges is not checked.
The job runs only when a push or PR changes `dsp-cli/`, `rust-toolchain.toml` or `check.yml`; a change to `MODULE.bazel` alone does not run it.

## Commands

| Recipe | What it runs |
|---|---|
| `just build` | `bazel build //...` |
| `just test` | `bazel test //...`, then the gate scripts' tests |
| `just check` | the gate scripts, `just`, `maudfmt` and pinned nightly `rustfmt` formatting, and clippy over every target, tests and the `manual` dsp-cli live targets included, with `-Dwarnings` |
| `just fmt` | `maudfmt`, then the pinned nightly `rustfmt` (`$RUSTFMT`, else rustup's), edition 2024 for dsp-cli and 2021 for the rest |
| `just run`, `just validate-data`, `just validate-cpe`, `just dsp-cli-run` | `bazel run --run_in_cwd`, so the binary runs from the repository root |
| `just css`, `css-release`, `css-editor`, `css-editor-release`, `css-mosaic` | builds a stylesheet target and copies it into the application's `public/assets/` |
| `just dev`, `dev-otel`, `dev-editor`, `dev-editor-otel`, `watch-mosaic-playground` | Tailwind `--watch` with the Bazel-pinned CLI, and bacon restarting the server's binary |
| `just repin [crate]` | re-resolves the crate universe and refreshes `Cargo.Bazel.lock` and `MODULE.bazel.lock` |
| `just audit` | `cargo-audit` and `osv-scanner` over `Cargo.Bazel.lock` and `dsp-cli/Cargo.lock` |
| `just rust-project` | writes `rust-project.json` for rust-analyzer |
| `just snap-accept <target>` | runs one test target from the checkout with `INSTA_UPDATE=always`, so `insta` rewrites the snapshots that changed |
| `just dsp-cli-test-live` | the `dsp-cli` live tests against a DSP stack, with the `DSP_TEST_*` variables and `DSP_TOKEN` passed through |
| `just canonicalize-projects` | runs the editor's canonical round-trip test from the checkout with `CANONICALIZE_PROJECT_FILES=1`, so it rewrites the committed project files |
| `just build-docker-dpe`, `build-docker-editor`, `build-docker-mosaic-playground` | builds an image and loads it into Docker as `local-scan/<name>:latest`; `just run-docker-*` runs it |
| `just bazel-docker-push <target> [flags] -- --tag <tag> [--repository <repository>]` | builds an image and pushes it with its `:image_push` target; CI only (`docker-publish` action) |
| `just image-smoke` | loads the three images and the DPE preview's, starts each, and expects 200 from `/healthz` (the playground: `/`; the preview: `/cpe/incunabula`) and exit 0 from the `healthcheck` subcommand |
| `just build-fuzz` | the libFuzzer binaries of the DPE fuzz targets, `--config=fuzz` |
| `just test-a11y-dpe`, `test-e2e-editor`, `test-a11y-editor` | builds the server with `--config=release` for this machine and the release stylesheet, then runs the Playwright suite with the binary's path in `ACCESS_SERVER_BIN` or `DEPOSIT_SERVER_BIN` |
| `just test-e2e-cpe`, `test-a11y-cpe` | builds `access-server` with `--config=release` for this machine, then runs CPE's Playwright suite with the binary's path in `ACCESS_SERVER_BIN`; no stylesheet build, since CPE's stylesheets are compiled into the binary |
| `just clean` | `bazel clean` |

A recipe that takes `FLAGS` passes them to Bazel, as CI passes `--config=ci` and the remote flags, for example `just test --test_output=errors`. A single package is plain Bazel: `bazel test //shared/telemetry/...`.

`bazel` is the Bazelisk command (`brew install bazelisk`, or the Nix dev shell). A first build fetches the toolchains and compiles the third-party crates, and takes several minutes; later builds are incremental.

## Adding a crate or a dependency

Third-party crates are declared once, in `MODULE.bazel`, as `crate.spec` lines with the union of the features every first-party crate needs. Targets name them as `@crates//:<name>`. To add one:

1. Add the `crate.spec` (for `dsp-cli`, also the dependency in `dsp-cli/Cargo.toml`).
2. Run `just repin`. It resolves the new spec and leaves every other locked version where it is. `just repin <crate>` moves one crate, which is how a transitive crate gets a security bump.
3. Add `@crates//:<name>` to the `deps` of the targets that use it.

New source files need no BUILD edit (`srcs` is a glob), but a new file a crate reads with `include_str!` or at run time goes into `compile_data` or `data`.

A first-party crate's `BUILD.bazel` is hand-written: `rust_library`, `rust_test` and, for integration tests, `rust_test_suite`, with `crate_name` always Cargo's name. A target is visible only to the packages listed in its `visibility`; a new dependency edge between first-party crates is one line there, in the provider's BUILD file. No first-party target is public.

Never run `bazel mod tidy`, also when Bazel's output suggests it: it removes `use_repo` lines the `llvm` extension needs. `MODULE.bazel.lock` and `Cargo.Bazel.lock` are regenerated (`just repin`), never merged by hand; after a rebase conflict, take `main`'s side and repin.

`just repin <crate>` is `cargo update --package <crate>`, which also re-resolves other packages' edges into that crate's dependency tree,
each to the highest locked version its requirement admits. spareval requires `md-5`, `sha1` and `sha2` each as `>=0.10,<0.12` and compiles only
when all three share one `digest`. The `md-5` and `sha1` 0.11 specs in `MODULE.bazel` keep 0.11 of all three in the lock, so every re-resolved edge
of spareval lands on 0.11. Without them, a repin moved only its `sha2` edge, and spareval failed with
``the trait bound `sha2::Sha256: md5::Digest` is not satisfied``. Read a repin's `Cargo.Bazel.lock` diff for edges of unrelated packages that moved.
See `docs/learnings/build-errors/cargo-update-rewires-spareval-digest-edges.md`.

CI runs with `--config=ci`, which sets `--lockfile_mode=error`: a `MODULE.bazel` change without the matching `MODULE.bazel.lock` fails.

## Clippy's configuration

`.bazelrc` points the clippy aspect at `bazel/clippy.toml`, one file for every crate, and allows `clippy::disallowed_methods` and `clippy::disallowed_types` by default. The file lists the ways to spawn a task or a thread, tokio's `JoinSet` as a type since it also spawns through `collect` and `extend`; a crate that must not spawn on its own denies both lints in its `lib.rs`, as `vre-bridge-server` does, and marks the two functions that may with `#[expect(clippy::disallowed_methods)]`. `expect` also fails the check when the configuration is not read. A `clippy.toml` anywhere else is ignored.

## Tests and the files they read

A test runs from its runfiles tree, where every file it declares in `data` is a symbolic link into the checkout. A target whose sources use `env!("CARGO_MANIFEST_DIR")` sets `rustc_env = {"CARGO_MANIFEST_DIR": "<package path>"}`: the relative path resolves from the runfiles root. Two consequences:

- A test that refuses symbolic links, as CPE's project discovery does, reads a `copy_to_directory` of its files with `root_paths = []`, which keeps their repository paths, and is tagged `no-sandbox`, because the local sandbox links each copied file again. `CARGO_MANIFEST_DIR` then points into the copy (`cpe-server`, `cpe-web`, `access-server`).
- `figment::Jail` moves the whole process into a temporary directory while a config test runs, and a relative path read by a test on another thread fails. A test target whose crate uses `Jail` sets `env = {"RUST_TEST_THREADS": "1"}`.

Snapshots are `data` of their test target. `just snap-accept <target>` accepts changed ones; review them with `git diff`.

`rust_test_suite` names each test crate `<suite>_<file>_test`, and `insta` names a snapshot after the crate, so integration tests with snapshots are one `rust_test` per file with `crate_name` set to the file stem instead (`dsp-cli`). `rules_rust` does not set `CARGO_BIN_EXE_<name>`: a test that runs a binary of its package sets it with `rustc_env = {"CARGO_BIN_EXE_dsp": "$(rootpath :dsp)"}` and the binary in `data`, and makes the runfiles-relative path absolute before use.

Bazel runs no doctests: `rust_doc_test` cannot link against the hermetic toolchain. A doctest is an `ignore` block, and a unit test carries its assertion.

A test whose result depends on something outside its inputs, as the `dsp-cli` live tests depend on the running DSP stack, is tagged `external`, so Bazel never reuses its result, and `no-remote-cache` when its environment holds a secret.

A crate with the `test-support` feature (the Deposit Area's `ports`, `store` and `web` crates) has a second library, `<name>_test_support`, built with the feature and marked `testonly`, so its fixtures cannot reach a production binary. It is a library, not an `alias` marked `testonly`: Bazel checks the flag on the target an alias resolves to, so production targets could still depend on the alias. Inside a test's graph every crate that has such a variant uses it, or two builds of one crate meet in a compile; a crate whose tests take a sibling's fixtures therefore runs them on its own variant (`rust_test(crate = ":editor_web_test_support")`).

## Stylesheets

Each application's stylesheet is a build action: `//areas/access/dpe:css`, `//areas/deposit/editor:css` and `//modules/mosaic/playground:css`, a `tailwind_css` rule (`tools/tailwind/defs.bzl`) running the Tailwind standalone CLI. The DPE and editor stylesheets are directories holding `app.<hash8>.css`, as `just css-release` and `just css-editor-release` write them; the playground's is `app.css`. Their output is byte-identical to the `just css*` recipes' at the same commit.

The entry files import `tailwindcss` with `source(none)`, so Tailwind reads only the files the target lists, and a class used in a file it does not list is silently missing from the stylesheet. Each scanned crate exports its `.rs` files as `tailwind_sources`, a glob over the whole package, tests included; a nested package exports its own. An `@source` line added to an entry file needs its files added to `srcs` of `:css` in the same edit: the dev loop's Tailwind watches the checkout and still shows the classes, the image does not. The entry files say so at their `@source` lines.

The CLI is pinned once, by the four `http_file`s in `MODULE.bazel`, one per platform, each with its `sha256`; `//tools/tailwind` picks the one for the machine that runs the action. The dev recipes' `--watch` runs the same binary, so the watch and the build cannot use different versions. A Tailwind bump edits the four URLs and hashes together. With the recipes building through Bazel, a new `@source` line whose files are missing from `:css` shows in the dev loop, which scans the checkout, and not in the release stylesheet or the image.

## Images

`//areas/access/server:image`, `//areas/deposit/server:image` and `//modules/mosaic/playground:image` are the DPE, editor and Mosaic playground images: a static musl binary, built for `//platforms:linux_x86_64_musl` through a transition, on distroless `static-debian13:nonroot`, pinned by digest in `MODULE.bazel`. distroless updates the tags of one Debian line at a time, so when a newer `-debianNN` line appears, the move to it is a re-pin there. Layers are built by `tar.bzl` (`tools/image/defs.bzl`): the binary, the public directory with the stylesheet, and the data directories, each entry owned by root with a fixed modification time. Environment, entrypoint, command, port and working directory are set on `app_image` in each BUILD file; an OCI image has no `HEALTHCHECK`, and both servers keep their `healthcheck` subcommand.

Each image has `:image_load`, which loads it into Docker as the tag the Scout workflow scans, and `:image_push`, which pushes to Docker Hub with the tags passed after `--`, or to the repository `--repository` names (`just bazel-docker-push //areas/access/server:image_push -- --tag <tag>`). Both are `manual`, so `//...` does not build images. The image recipes add `--config=release`, the profile the published binaries are built with, and `--stamp` for each server's version ([Version stamping](#version-stamping)). These images are what CI publishes, deploys as previews and scans ([Deployment](./deployment.md#reusable-actions)); the DPE preview deploys `//areas/access/server:image_preview`, the DPE image plus the `testonly` 0803 fixture of `sync` and `media`.

The images are `linux/amd64` only; on an arm64 Mac, Docker runs them emulated.

## Fuzz targets

`//areas/access/dpe/server/fuzz` holds the five DPE fuzz targets as `cc_fuzz_test` (`rules_fuzzing`), after Sipi's: `fuzz_target.cc` is libFuzzer's entry point and calls `dpe_fuzz_entry`, which each target's `rust_static_library` shim in `shims/` defines. Without `--config=fuzz` the engine is `replay`, which needs no libFuzzer runtime, so `bazel test //...` builds and runs the five targets on every platform; with no corpus checked in, that run checks that they build and link. `--config=fuzz` (`.bazelrc`) switches to libFuzzer, builds with `-c opt` and instruments the Rust crates with SanitizerCoverage on stable Rust, with debug assertions and overflow checks on.

`just build-fuzz` builds `<target>_bin` for each and prints the binaries' paths under `bazel-out/` (not `bazel-bin/`, which follows whichever configuration was built last). Run a binary directly with a corpus directory, not through `bazel run`, whose sandbox discards the corpus the run grows:

```bash
just build-fuzz
<printed path of tab_validation_bin> areas/access/dpe/server/fuzz/corpus/tab_validation \
  -artifact_prefix=areas/access/dpe/server/fuzz/artifacts/ -max_total_time=60 -max_len=4096
```

`-artifact_prefix` keeps a crashing input out of the repository root: libFuzzer writes it as `crash-<sha1>` to that directory, which must exist. `corpus/` and `artifacts/` are git-ignored. The nightly `fuzz.yml` builds the binaries with `just build-fuzz` and runs each with its cached corpus, writing a crash to `artifacts/<target>/`.

## Version stamping

Each server answers `GET /version` with its build version, a value of a small stamped library: `access-server` with `access-version`'s `VERSION` (`//areas/access/server/version`), `ACCESS_VERSION`; `deposit-server` with `deposit-shell`'s `VERSION`, `DEPOSIT_VERSION`, which the editor's footers show too. A build with `--stamp` takes each from `tools/workspace_status.sh`, which reads the environment variable of that name (`ACCESS_VERSION=1.2.3 bazel build --stamp //areas/access/server:access_server`, `DEPOSIT_VERSION=1.2.3 bazel build --stamp //areas/deposit/server:deposit_server`) and emits `dev` when it is unset. A build without `--stamp`, every test build included, reads `dev`, so a new commit relinks no test.

The image workflows of each service set its variable ([Deployment](./deployment.md)):

- on `main` (`dpe-docker-publish.yml`, `editor-docker-publish.yml`): the image tag, the `git describe --tags --match 'v*'` form without the `v` (`0.9.3-50-g5463fbf0`);
- on a release (`dpe-release-publish.yml`, `editor-release-publish.yml`): the release version, the tag without the `v`;
- on a preview (`cloud-run-dpe-pull-request.yml`, `cloud-run-editor-pull-request.yml`): `pr-<N>-<sha7>`, from the pull request's head SHA. The image tag is `pr-<N>`, so the version tells two pushes of one pull request apart. The head SHA, not `HEAD`: on `pull_request` the checkout is a merge commit.

Each stamped library names its value in an env file (`access_version.env`, `deposit_version.env`, `NAME={STABLE_NAME}`), attached through `rustc_env_files` under a `select` on its `:stamped` setting (`--stamp`) only: unstamped, `rules_rust` would pass the placeholder through as the literal value. Without the file the variable is unset, and `option_env!` falls back to `dev`. A library ignores `--stamp` unless it sets `stamp = -1`.

Only `access_version` and `deposit_shell` are stamped. Under `--stamp`, `rules_rust` makes Bazel's volatile status file, which holds a timestamp, an input of a stamped crate's compile action, so that action never comes from the remote cache. The server binaries (`access_server`, `deposit_server`, `mosaic_playground`) read no stamp value and set `stamp = 0`; stamped, each image build would compile its binary again with fat LTO, about 100 s each (DEV-8142). So a version lives in a library, never in a binary's crate.

## Remote cache and execution

In CI, the `bazel-setup` action adds the remote cache and executor flags for DaSCH's NativeLink endpoint. Without the secrets (a pull request from a fork, Dependabot) the flags are empty and the build runs cold and local. So does every pull request while the endpoint is down. Pull requests write to the same cache instance as `main`, and a pull request's workflow holds the client certificate, so it can write any result. A build that publishes an image therefore takes no action result from the cache: the `docker-publish` action adds `--noremote_accept_cached`, Bazel sends `skip_cache_lookup`, and NativeLink neither reads the cache for the action nor joins a run of the same action already in flight, so every action runs again on the executor. The executors themselves are shared: a pull request's actions run on the same workers. Only a pull request's own preview takes cached results. The action also builds before it logs in to Docker Hub, so the build's code never runs beside the token. The `check` and `test / ubuntu / stable` timeouts are twice the slowest warm run of their Bazel steps; a cold run (a fork, Dependabot, the endpoint down) takes longer.

## Disk cache

Every checkout and worktree has its own output base, so without a shared cache a new worktree builds everything from scratch. `.bazelrc` sets `--disk_cache=~/.cache/bazel-disk`, the path dsp-api uses too: action results are keyed by content hash, so all checkouts, worktrees, branches and both repositories share one cache. Bazel garbage-collects it once a server has been idle for 5 minutes, down to 20 GB and dropping entries older than 30 days. CI turns it off: the `bazel-rbe` action appends `build --disk_cache=` to `user.bazelrc`, since its runners are ephemeral and use the remote cache.

A disk cache hit counts as a remote cache hit for `--remote_download_outputs`. Locally Bazel's default, `--remote_download_toplevel`, writes the requested targets' outputs to `bazel-bin` and leaves intermediate ones in the cache. CI sets `--remote_download_minimal` (`build:ci`), which leaves the requested targets' outputs in the remote cache too, so a recipe that reads a built file by path passes `--remote_download_toplevel` after its Bazel flags, as `_css-copy`, `_release-bin` and `build-fuzz` do: `--config=ci` expands where it stands, and the last value wins.

## Downloads and mirrors

External archives are fetched from their upstream URLs unless `bazel/downloader.cfg`, read through `--downloader_config` in `.bazelrc`, lists a mirror for the host; each archive's `integrity` hash rejects a mirror that serves other bytes. The musl source the `llvm` toolchain builds the images against comes from Bazel's mirror first, because musl.libc.org is unreachable at times. A download that times out in CI with the upstream down gets a `rewrite` line there.

## IDE setup

rust-analyzer reads `rust-project.json`, which `just rust-project` generates from the Bazel graph (git-ignored, it holds absolute paths). Re-run it after adding or moving a target. Under `dsp-cli/`, rust-analyzer finds `dsp-cli/Cargo.toml` first and uses it unless `rust-analyzer.linkedProjects` points at `rust-project.json`.

## Personal settings

`user.bazelrc` at the repository root is read if it exists and is git-ignored, for flags such as another `--disk_cache` path, or `--disk_cache=` to turn the disk cache off.
