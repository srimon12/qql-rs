# QQL release procedure

All public packages use one repository version. The current release is `0.6.0`;
the corresponding Git tag is `v0.6.0`. The QQL language specification version
(`1.9`) is independent from the package release version.

## Published artifacts

| Registry | Packages |
|---|---|
| crates.io | `qql-core`, `qql-plan`, `qql-protocol`, `qql-embed`, `qql-convert`, `qql`, `qql-edge`, `qql-cli` |
| PyPI | `pyqql`, `pyqql-edge` |
| npm | `@veristamp/nqql`, `@veristamp/nqql-edge`, `qql-wasm` |
| VS Code Marketplace | `srimon12.qql-lang` (extension version matches the workspace release; currently `0.6.0`) |
| GitHub Releases | Standard (`qql-*`) and Full (`qql-full-*`) CLI archives, `SHA256SUMS`, and CycloneDX SBOMs (`qql-rust-<version>.cdx.json`, `qql-lang-vscode-<version>.cdx.json`) (archives contain a single `qql` binary) |

`qql-conformance`, `qql-grammar-gen`, and the Rust implementation crates for
Python, Node.js, and WASM set `publish = false` and must never be sent to
crates.io.

The native Node.js packages use platform packages. The first supported targets
are:

- Linux x86-64 with glibc;
- Linux ARM64 with glibc;
- macOS Apple Silicon;
- Windows x86-64.

FastEmbed model weights are downloaded on first use. They are not included in
Python wheels, npm packages, or CLI archives.

## One-time registry setup

Create a GitHub Actions environment named `release`, restrict its deployment
policy to tags matching `v*`, and add:

- `CRATES_IO_TOKEN` for the crates.io publishing account;
- `NPM_TOKEN` only for the first npm publication (optional after OIDC is wired).

crates.io still uses `CRATES_IO_TOKEN` for the 0.6.0 release. Migrating
crates.io publication to Trusted Publishing is an optional follow-up and is not
required for this release.

### npm Trusted Publishing (required after first publish)

npm Trusted Publishing is **per package**. Configuring only the meta packages
is not enough — every platform package also needs its own Trusted Publisher.

For **each** of the packages listed below, on npmjs.com → Package → Settings →
Trusted Publisher, set **exactly**:

| Field | Value |
|---|---|
| Organization or user | `srimon12` |
| Repository | `qql-rs` |
| Workflow filename | `release.yml` (filename only, including extension) |
| Environment name | `release` |
| Allowed actions | `npm publish` |

Packages that must each have a Trusted Publisher:

```text
@veristamp/nqql
@veristamp/nqql-linux-x64-gnu
@veristamp/nqql-linux-arm64-gnu
@veristamp/nqql-darwin-arm64
@veristamp/nqql-win32-x64-msvc
@veristamp/nqql-edge
@veristamp/nqql-edge-linux-x64-gnu
@veristamp/nqql-edge-linux-arm64-gnu
@veristamp/nqql-edge-darwin-arm64
@veristamp/nqql-edge-win32-x64-msvc
qql-wasm
```

The first npm release still needs a short-lived granular access token because
npm can only attach Trusted Publishing after a package exists. Create a token
with package read/write access, permission to bypass 2FA for CI, and the
shortest practical expiration. Store it in the `release` GitHub environment for
that first publish only. After every package exists and Trusted Publishers are
configured, remove `NPM_TOKEN` — the release workflow authenticates via OIDC
(`id-token: write`) and does not use `NODE_AUTH_TOKEN`.

**CI requirements for OIDC** (enforced in `release.yml`):

- Node.js ≥ 22.14 (workflow uses Node 24 for publish jobs)
- npm CLI ≥ 11.5.1 (`npm install -g npm@latest` before publish)
- Job permission `id-token: write`
- GitHub-hosted runners only (self-hosted is not supported by npm OIDC)
- Do **not** point `actions/setup-node` at a token-backed `registry-url` for
  publish jobs; an empty `_authToken` in `.npmrc` blocks OIDC and yields
  `ENEEDAUTH`

### PyPI Trusted Publishing

Configure PyPI trusted publishers for both packages. The release workflow uses
separate GitHub environments:

| Package | GitHub environment |
|---|---|
| `pyqql` | `release-pyqql` |
| `pyqql-edge` | `release-pyqql-edge` |

For each pending/active publisher on PyPI:

- owner/repository: `srimon12/qql-rs`
- workflow: `release.yml`
- environment: match the table above

For projects that do not exist on PyPI yet, create pending trusted publishers
before pushing the first tag. PyPI creates each project on its first successful
OIDC publication, so no PyPI API token is required.

### VS Code Marketplace Trusted Publishing

Configure a Trusted Publishing policy for the `srimon12` publisher at
`https://marketplace.visualstudio.com/manage/publishers/srimon12/trustedpublishing`
with **exactly**:

| Field | Value |
|---|---|
| Policy name | `Release workflow` |
| Provider | GitHub Actions |
| Repository owner | `srimon12` |
| Repository | `qql-rs` |
| Workflow | `release.yml` (filename only, including extension) |
| Environment | `release` |

The `publish-vscode` job runs in the `release` environment with
`id-token: write` and publishes with `@vscode/vsce publish --oidc` (the vsce 4
CLI is pinned in `editors/vscode/package-lock.json`). It exchanges the GitHub OIDC
token for a short-lived Marketplace credential; no PAT is stored. If the
policy's environment changes, update the job and this table together.

Do not create the first tag until all package names and publishing identities
have been verified.

## Branch protections

Configure repository rules for `main`:

- require a pull request before merging;
- require the CI checks;
- block force pushes and branch deletion;
- apply the rules to administrators;
- do not allow direct pushes.

Protect `dev` with required CI checks and pull requests as well. The checked-in
CI workflow additionally rejects a pull request into `main` unless its source
branch is exactly `dev`.

Workflow files cannot enforce repository permissions by themselves. The
server-side branch rules are therefore mandatory.

## Prepare a release

1. Work on a topic branch created from `dev`.
2. Synchronize every version site from the single source of truth (`VERSION`):

   ```bash
   python3 scripts/check_release.py set 0.6.0
   ```

   This rewrites the root `Cargo.toml` (`[workspace.package]` and the internal
   `[workspace.dependencies]` pins), the crate manifests with literal internal
   path dependencies, both Python `pyproject.toml` files, both npm
   `package.json` files (including platform `optionalDependencies`), the VS Code
   extension `package.json` and `package-lock.json` root versions, and every
   release-version mention in this document, then refreshes `Cargo.lock` and
   re-validates the metadata. `bump major|minor|patch` derives the target from
   `VERSION`; add `--dry-run` to list the files first.
3. Rebuild the bundled editor WASM so it ships the new parser:

   ```bash
   wasm-pack build crates/qql-wasm --release --target nodejs --out-dir ../../editors/vscode/wasm
   ```

   The extension loads the bundle with plain `require()` in a CommonJS
   context, so the **`nodejs` target is required**. A `--target bundler`
   rebuild produces an ESM entry that imports `./qql_wasm_bg.wasm`, which
   Node 22 (CI) and the VS Code extension host cannot load
   (`ERR_UNKNOWN_FILE_EXTENSION`).

   The extension ships this copy; a stale bundle means diagnostics and
   formatting reject syntax that the grammar, snippets, and completions
   advertise. Verify the exports (e.g. `formatQuery`) exist in
   `editors/vscode/wasm/qql_wasm.d.ts` before continuing.
4. Move the `[Unreleased]` notes in `CHANGELOG.md` into a `[0.6.0]` section
   dated today. The script never edits the changelog; check mode fails until
   the section exists.
5. If the Qdrant protocol pin moves, re-sync the vendored API surfaces:

   ```bash
   python3 scripts/sync_qdrant_api.py --update --ref v1.21.0
   ```

   This refreshes `crates/qql-runtime/openapi.json` and the vendored protos
   from upstream Qdrant at an immutable commit, records the pin in
   `scripts/qdrant-api-manifest.json`, and is enforced by the CI
   `Qdrant API sync` job (`--check`).
6. If the extension changed, run `npm run check` and `npm test` inside
   `editors/vscode/`. The extension version tracks the workspace release
   through `editors/vscode/package.json` and `package-lock.json`; never bump it
   separately. VSIX binaries are never committed, and the release workflow
   publishes the extension automatically after everything else.
7. Update user-facing installation documentation and the remaining prose
   version mentions: `editors/vscode/README.md` (extension packaging version),
   `bench/README.md` (historical results only), and the website installation
   snippets / landing copy.
8. Validate synchronized metadata:

   ```bash
   python3 scripts/check_release.py --version 0.6.0
   ```

9. Open a pull request into `dev` and let CI pass.
10. Run the `Release` workflow manually from `dev`.

A manual Release run builds and packages every artifact but skips every
publishing job. Download and inspect:

- eight `.crate` archives;
- Standard and Full CLI archives for each supported target;
- both Python wheels for each supported target;
- root and platform npm tarballs;
- the `qql-wasm` npm tarball;
- the VS Code extension VSIX (`qql-lang.vsix`);
- the Rust workspace and VS Code CycloneDX SBOMs and `SHA256SUMS`.

The manual run also executes the `preflight` gate and cargo-deny audit, per-OS
build matrix, SBOM generation, packaging, and artifact attestation without any
publishing jobs.

Install the artifacts in clean temporary projects before approving the release.

## Publish

1. Open the release pull request from `dev` into `main`.
2. Merge it after every required check passes.
3. Update the local `main` branch and confirm its commit:

   ```bash
   git switch main
   git pull --ff-only origin main
   python3 scripts/check_release.py --version 0.6.0
   ```

4. Create an annotated tag on that exact commit:

   ```bash
   git tag -a v0.6.0 -m "QQL 0.6.0"
   git push origin v0.6.0
   ```

   Tags are immutable. Pushing an already-existing tag fails in git; never use
   `git push --force` or move a published tag. The release preflight additionally
   rejects a duplicate or force-pushed tag and any tag whose GitHub Release
   already exists before builds or publishes start.

Only the tag push can publish. The `preflight` job verifies that:

- the tag is new and not already released;
- the tag version matches every package, including the VS Code extension;
- the tagged commit is already contained in `origin/main`;
- grammar generation, language conformance, and formatting pass (Clippy and
  tests are enforced by pull-request CI before the release reaches `main`);
- the release security audit (`cargo deny check advisories bans licenses sources`)
  passes;
- the Rust workspace and VS Code SBOMs are generated;
- all platform artifacts are built, checksummed, and attested before any
  registry job begins.

crates.io publication follows dependency order:

```text
qql-core
├── qql-plan
├── qql-protocol
├── qql-convert
└── qql-embed
    └── qql
        └── qql-edge
            └── qql-cli
```

The workflow waits for each newly published dependency to appear in the
crates.io index before publishing its dependents. Native npm platform packages
are published before their root dispatcher packages. GitHub Releases are
published after all registries. The VS Code extension (`publish-vscode`) runs
last, only after crates.io, PyPI, npm, and GitHub Releases all succeed, using
Marketplace Trusted Publishing (OIDC, no PAT).

## Verification and trust

Release artifacts are built on GitHub-hosted runners by the tagged `Release`
workflow. The trust root is keyless Sigstore OIDC through GitHub Artifact
Attestations; no GPG or cosign keys are used.

- **Build provenance**: every release artifact (crates `.crate`, CLI archives,
  Python wheels, npm tarballs, the `qql-wasm` tarball, VSIX, both SBOMs, and
  `SHA256SUMS`) gets a build provenance attestation from `actions/attest`.
  Verify any downloaded file with:

  ```bash
  VERSION=0.6.0
  gh attestation verify "qql-${VERSION}-x86_64-unknown-linux-gnu.tar.gz" --repo srimon12/qql-rs
  gh attestation verify qql-lang.vsix --repo srimon12/qql-rs
  gh attestation verify "pyqql-${VERSION}-"*.whl --repo srimon12/qql-rs
  ```

- **SBOMs**: `qql-rust-<version>.cdx.json` is one merged CycloneDX SBOM for the
  Rust workspace (generated with `cargo-cyclonedx` and merged with the
  CycloneDX CLI), and `qql-lang-vscode-<version>.cdx.json` is the VS Code
  extension CycloneDX SBOM generated with `npm sbom --sbom-format cyclonedx`.
  Both files are attached to the GitHub Release and have provenance
  attestations; the Rust-built artifacts also carry an SBOM predicate
  attestation for the Rust SBOM, and the VSIX carries one for the extension
  SBOM. Verify with `gh attestation verify <sbom-file> --repo srimon12/qql-rs`.
- **PyPI**: `pyqql` and `pyqql-edge` use PyPI Trusted Publishing with PEP 740
  attestations enabled; each wheel is uploaded byte-for-byte from the attested
  workflow artifact and PyPI exposes its attestation on the release page.
- **npm**: every package is published with `--provenance` under npm Trusted
  Publishing using the exact attested tarballs. Verify with
  `npm view @veristamp/nqql@0.6.0 dist.attestations --json` or
  `npm audit signatures` in a project that installed the packages.
- **VS Code**: the Marketplace publication uses Trusted Publishing (OIDC, no
  PAT) and uploads the exact attested `qql-lang.vsix`.
- **Release audit gate**: before any registry job runs, the `preflight` job
  runs `cargo deny check advisories bans licenses sources` against `deny.toml`;
  failure blocks all publishing. CLI binaries are built with `cargo-auditable`
  to embed dependency metadata for offline inspection.
- **Checksums**: `SHA256SUMS` covers the CLI archives and both SBOM files
  attached to the GitHub Release; verify with `sha256sum -c SHA256SUMS` after
  downloading them.

crates.io publication still uses `cargo publish` with `CRATES_IO_TOKEN` for
0.6.0. `cargo publish` repackages from the tagged source and generates a
publish-time `Cargo.lock`, so registry `.crate` bytes can differ from the
packaged `.crate` artifacts covered by the attestation; moving crates.io to
Trusted Publishing is an optional follow-up.

No Syft or Grype is used. Python wheels have no Python runtime dependencies and
the npm platform/meta packages add no runtime dependencies beyond their Rust
binaries, so no per-wheel pip SBOMs or extra per-package npm SBOMs are produced.

## Verify the public release

After the workflow succeeds:

```bash
cargo info --registry crates-io qql-core@0.6.0
cargo info --registry crates-io qql-convert@0.6.0
cargo info --registry crates-io qql@0.6.0
cargo info --registry crates-io qql-edge@0.6.0
cargo install qql-cli@0.6.0 --locked --features edge

python -m pip install pyqql==0.6.0
python -m pip install pyqql-edge==0.6.0

npm view @veristamp/nqql@0.6.0
npm view @veristamp/nqql-edge@0.6.0
npm view qql-wasm@0.6.0

code --install-extension srimon12.qql-lang@0.6.0
```

Install the CLI archive on at least one platform and verify
`qql version`, parsing, remote execution, and `qql --edge config edge` / `qql --edge doctor` (requires `--features edge`).

Registry releases are immutable. Never rebuild different bytes under an
already published version. If publication fails halfway through, inventory
every registry first, preserve the successful artifacts, and resume only the
missing packages with the exact same build outputs.
