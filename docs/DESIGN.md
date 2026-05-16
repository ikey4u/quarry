# Quarry — Design

Quarry is a manifest-driven dependency tool for projects that vendor third-party source. It replaces git submodules with a reproducible workflow: declare dependencies in `Quarry.toml`, materialize them under `.quarry/`, and maintain local changes as git-format patches under a configurable `patches/` directory.

Quarry embeds Git (libgit2). It does not invoke the system `git` binary.

---

## Goals

| Goal | Approach |
|------|----------|
| Avoid submodule friction | Single manifest, one `quarry sync` after clone |
| Avoid lock-file merge conflicts | Pin versions only in `Quarry.toml` (`rev`) |
| Keep the main tree clean | All materialized state lives in `.quarry/` (gitignored) |
| Reviewable local changes | Patches as git diffs under `patches/` (committed) |
| Large / nested dependency trees | Recursive manifests; one root `.quarry/` |
| Reproducible CI | `quarry sync` + `quarry verify` |

## Non-goals

- Transitive version resolution or package registries
- Building or linking dependencies (left to CMake, etc.)
- Invoking the host `git` executable

---

## Repository layout

```
project/
  Quarry.toml          # committed — sources, revs, patch references
  patches/             # committed — default patch root (see patches-dir)
  .quarry/             # gitignored — deps, cache, meta, edit markers
  .gitignore           # must include .quarry/
```

After `rm -rf .quarry`, running `quarry sync` rebuilds `.quarry/deps/` from `Quarry.toml` and patch files.

---

## Configuration

### Project root

The **project root** is the nearest ancestor directory (from the current working directory) that contains a root `Quarry.toml`. Path resolution for `quarry-dir` and `patches-dir` is relative to this root.

### `Quarry.toml`

```toml
[project]
name = "my-app"
quarry-dir = ".quarry"      # default: ".quarry"
patches-dir = "patches"     # default: "patches" (relative to project root)

[dependencies.libfoo]
source = "git+https://github.com/org/libfoo.git"
rev = "a1b2c3d4e5f6789..."   # commit SHA strongly recommended
shallow = false              # optional

[[dependencies.libfoo.patches]]
path = "libfoo/0001-fix.patch"   # relative to patches-dir

[dependencies.zlib]
source = "https://example.com/zlib-1.3.tar.gz"
rev = "1.3"
hash = "sha256:..."            # optional integrity check on download
```

| Field | Required | Description |
|-------|----------|-------------|
| `project.quarry-dir` | no | Directory for checkouts and cache (default `.quarry`) |
| `project.patches-dir` | no | Root for patch files (default `patches`) |
| `dependencies.<name>.source` | yes | `git+<url>` or HTTP(S) URL to archive |
| `dependencies.<name>.rev` | yes | Commit SHA, tag, branch, or archive version label |
| `dependencies.<name>.shallow` | no | Shallow git clone when true |
| `dependencies.<name>.hash` | no | `sha256:<hex>` for archive downloads |
| `dependencies.<name>.patches[].path` | no | Patch file relative to `patches-dir` |

There is **no lock file**. Use full commit SHAs for git dependencies when reproducibility matters. Run `quarry pin` to resolve tags/branches to SHAs in the manifest.

### Patch discovery

Patches are applied in this order:

1. Explicit `[[dependencies.<name>.patches]]` entries in the manifest that defines the dependency.
2. Auto-discovered files in `{patches-dir}/<name>/*.patch` (sorted by path), for names like `libfoo` or nested `libfoo/baz`.

### Nested manifests

A dependency checkout may contain its own `Quarry.toml`. During `quarry sync`, after fetching and patching a dependency, Quarry recurses into nested manifests.

- A single `.quarry/` directory exists at the **project root**.
- Nested paths: `.quarry/deps/libfoo/deps/baz/`.
- `patches-dir` is always the **root** manifest’s `patches-dir`.
- CLI dependency ids use slash paths: `quarry patch libfoo/baz`.

---

## `.quarry/` contents

| Path | Purpose |
|------|---------|
| `.quarry/deps/` | Materialized source trees |
| `.quarry/cache/mirrors/` | Bare git mirrors per remote URL |
| `.quarry/cache/archives/` | Downloaded HTTP archives |
| `.quarry/meta/<id>.oid` | Last synced revision metadata |
| `.quarry/edit/<id>.oid` | Baseline marker set by `quarry edit` |

---

## Materialization model

### Sync pipeline

For each dependency (depth-first):

1. **Fetch** — git: clone/fetch via mirror cache; archive: HTTP download with optional `sha256` check.
2. **Checkout** — git: checkout `rev`; archive: extract tarball/zip to destination.
3. **Patch** — apply manifest and auto-discovered patches (git diffs via libgit2).
4. **Recurse** — if `Quarry.toml` exists in the checkout, sync nested dependencies.

### Patch format

Unified diffs in **git diff** format (`git patch` compatible), produced via libgit2 `Patch::to_buf` and applied via `git apply` APIs.

### Workflows

**Edit / refresh**

1. `quarry edit <name>`
2. Edit files under `.quarry/deps/...`
3. `quarry patch <name>` — writes/updates `patches/` and manifest patch entries

**Upgrade**

1. `quarry bump <name> --rev <new>` or edit `rev` in `Quarry.toml`
2. `quarry update <name>` — fetch, checkout, re-apply patches; reports per-patch conflicts
3. Fix conflicts, then `quarry patch <name>`

---

## CLI

| Command | Description |
|---------|-------------|
| `quarry init [--name]` | Create `Quarry.toml`, `patches/`, `.gitignore` entry |
| `quarry sync [name]` | Materialize all or one dependency subtree |
| `quarry sync --continue-on-error` | Sync all deps; report failures at end |
| `quarry add <name> --git <url> --rev <rev>` | Add dependency (supports nested `parent/child`) |
| `quarry add <name> --url <url> --rev <ver> [--hash]` | Add HTTP archive dependency |
| `quarry remove <name> [--patches]` | Remove from manifest and disk |
| `quarry edit <name>` | Mark dependency ready for local edits (git only) |
| `quarry patch <name>` | Generate git diff patches (git only) |
| `quarry diff <name>` | Print diff vs pinned rev (git only) |
| `quarry pin <name>` | Write current checkout **HEAD** SHA to manifest (git) |
| `quarry pin <name> --manifest-rev` | Resolve manifest `rev` (tag/branch) to SHA (git) |
| `quarry bump <name> --rev <rev>` | Update `rev` and re-sync with patch replay |
| `quarry update <name> [--rev]` | Re-fetch and re-apply patches |
| `quarry status` | Sync state, dirty trees, patch counts |
| `quarry verify` | CI: deps present, patches apply on clean checkout |
| `quarry clean [--cache]` | Remove `.quarry` (keep cache with `--cache`) |

Global: `-C <path>` — project root discovery from `<path>`.

Build system integration (CMake export, etc.) is intentionally out of scope for early releases; point your build at `.quarry/deps/<name>` manually.

---

## Embedded Git

Quarry uses **libgit2** (`git2` crate):

- Bare mirrors under `.quarry/cache/mirrors/` for remote URLs
- Local path sources clone directly (no mirror)
- Shallow fetch/clone when `shallow = true`
- Patch generation and apply without the `git` CLI

HTTP archives use **ureq** with `sha256` verification. Supported formats: `.tar.gz`, `.tar`, `.zip` (including single top-level directory stripping).

---

## CI integration

```yaml
- run: quarry sync
- run: quarry verify
```

Commit `Quarry.toml` and `patches/`. Add `.quarry/` to `.gitignore`.

---

## Implementation modules

| Module | Responsibility |
|--------|----------------|
| `config` | `Quarry.toml` parse/serialize |
| `project` | Root discovery, `SyncContext` |
| `deps` | Resolve `libfoo/baz`, walk dependency tree |
| `git` | libgit2 clone, checkout, diff, apply, pin |
| `archive` | HTTP download, extract, hash verify |
| `patches` | Collect, apply, register patch files |
| `sync` | Sync, verify, status, update, bump |
| `patch` | patch, diff, edit, pin |
| `init` / `remove` | Project bootstrap and removal |
