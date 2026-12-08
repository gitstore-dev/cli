# Remote CLI validation archive

Historical implementation checkpoints for contributors. For usage, read the
[user guide](../../remote-cli.md). For current build instructions and limitations,
see [contributor documentation](../README.md). Older measurements and claims below
apply to their recorded checkpoints, not automatically to the current build.

## Alpha.9 client increment — 2026-11-08

`sh scripts/test-capabilities.sh` passed 29 focused Rust cases, 48 actual CLI
controlled GraphQL requests and all three saved Postman collections (2 + 4 + 4
requests/assertions, zero failed). Rust cases cover authoring/export fidelity,
static-user login/consuming refresh/confirmed logout, real persistence I/O failure,
scope isolation, all five typed watch protocols, duplicate reconnect, expiry,
pre-bookmark gap, wrong scope, oversized frames, slow readers and interruption.

Actual CLI output:

```text
PASS: actual gs CLI exercised 48 controlled GraphQL requests, failure scenarios, authoring/read/delete and zero-write gates.
```

Saved collection summaries printed 2/4/4 executed requests and assertions, each
with zero failed. Postman also printed exactly:

```text
No authorization data found. Please use the `postman login` command.
```

Local execution still passed. No login, cloud push or publication occurred. Full
stdout was retained locally at `/private/tmp/gs-alpha1-capabilities-current.log`.
These are controlled receipts; the separate pinned-image result and exact image
identities are recorded in [release-qualification.md](release-qualification.md).

**Recorded**: 2026-10-29. **Scope**: the unblocked increment in
[specs/002-m1-remote-cli](../../../specs/002-m1-remote-cli/spec.md), not full PRD M1 release.

The 30 command records/restricted subsets have development implementations in the
Rust workspace. [Tasks](../../../specs/002-m1-remote-cli/tasks.md) track code and applicable
checks. [Remote command documentation](../../remote-cli.md) lists supported behavior;
[configuration](../../configuration.md) supplies existing-credential bootstrap.

## Checks and environment

Local host: macOS 26.6.1, arm64. Rust 1.96.0, git2 0.21.0, libgit2 1.9.7,
reqwest 0.13.5 with rustls, Postman CLI 1.75.0. The exact dependency resolution is
`Cargo.lock`; [license inventory](../../dependencies.json) covers all resolved platforms.
No server working-tree changes or production credentials were used.

| Check | Evidence / result |
| --- | --- |
| Locked Rust build, rustfmt, Clippy with warnings denied | Pass locally |
| Rust unit/process/loopback suite | 46 tests pass; native-store and published-image checks intentionally ignored in the default suite |
| Real `gs` through Postman simulation | 38 CLI requests pass, including real serialization, read/list/create/delete, ordered partial batch failure, no-write gates and transport failures |
| Saved Postman collection | 2 requests and 2 assertions pass; zero failures |
| Postman collection lint | 2 request files; zero errors/warnings |
| RustSec audit | Zero reported vulnerabilities and maintenance warnings at review time |
| Dependency license inventory | 266 resolved packages; all have license identifiers. This is not a release notices/packaging approval |
| CI configuration | Linux x86_64/macOS arm64 build/format/lint/tests; controlled HTTP suite and published-image Compose target on Linux. Hosted jobs not run in this session |
| Native Keychain/Secret Service smoke check | Not run; explicit ignored test uses a disposable synthetic entry when opted in |
| Published GitStore images | Pass locally against isolated `:latest` memdb stack: bootstrap, resource operations, clone/no-op sync/push/reclone; see image evidence below |
| External provider compatibility | Not run |
| Release provenance / publication | Not run; no binary published, no release credentials/workflow introduced |

The checked-in HTTP simulation is derived from the committed public contract at
`b6c866421dbcf43994565f847553c1f6aec83994`, with source hashes recorded under
`crates/gs/tests/fixtures/upstream/`. Synthetic transport/error probes do not establish
new public fields or server guarantees. No owning-team mock was retrieved: no owning
workspace is bound and the local collection run was unsigned-in. Nothing was pushed
to a cloud workspace.

## Important implementation evidence

- Local commands use isolated temporary config in tests. Atomic-write failure and
  concurrent switches preserve valid state; flags/environment/context source reporting
  and proxy-prefix isolation are exercised. Explicit token output is tested separately
  from redacted status/diagnostics and unsafe-file rejection.
- GraphQL tests preserve partial response data/errors/extensions while returning a
  nonzero category. Queries have bounded transient retries; mutations are not retried.
  Malformed/oversized response, 401/403, rate limit, timeout and lost-response scenarios
  exercise the actual process/HTTP client. Invalid later author input submits nothing;
  a remote batch failure leaves accepted/unknown/not-submitted outcomes explicit.
- Authoring covers exact Unicode/blank-line/trailing-newline body content, typed
  nested inputs, duplicate/unknown/controller-owned fields, namespace conflict and
  document-count bounds. JSON inspection is not advertised as hydrated export.
- Git tests run the CLI with no Git executable on PATH, create repositories through
  libgit2, and serve controlled upload-pack/receive-pack responses. They cover clone
  naming/tracking/empty destination, clean/no-op/fast-forward/behind/divergent history,
  subdirectories, detached and saved refs, ambiguous/mismatched targets, concurrent
  advancement, per-ref rejection, redirect/timeout/auth failures and hostile ambient
  configuration. Lost push response can follow a committed fixture ref; the client
  retains the revision and reports unknown submission without retrying.
- A small reqwest subtransport supplies HTTP I/O to libgit2's maintained smart protocol.
  This fixes the same-host redirect exception in libgit2's built-in policy and enforces
  absolute deadlines. Libgit2 still owns Git negotiation, packs, objects and ref updates;
  no Git executable or custom send-pack implementation is used. Outgoing packs spool
  to an owner-only temporary file; incoming responses stream to the library. Progress
  redacts credentials even when split across callback chunks.
- Linux Secret Service access refuses locked/ambiguous entries without invoking an
  unlock prompt. macOS permits the Keychain dialog only for interactive use and
  otherwise disables it (FR-019); denial classification is unit-tested, the dialog
  itself is not exercised. These code paths still need
  native OS-store smoke and supported-host evidence; file input is an explicit option,
  never an automatic fallback.

## Success criteria and release boundaries

| Criterion | Result / limit |
| --- | --- |
| SC-001: local usability/isolation | Pass for tested local/file-input cases; native-store behavior not claimed from mocks |
| SC-002: remote public-operation behavior | Controlled scenarios and isolated published-image acceptance pass; external providers remain unverified |
| SC-003: deterministic failures/no secret leakage | Pass for exercised local/controlled invalid-input, selection, auth, partial-error and gate cases |
| SC-004: clone/sync safety | Pass in disposable library-backed Smart HTTP fixtures, without Git executable |
| SC-005: truthful outcomes | Pass in exercised API/Git cases; waits remain unsupported before writes |
| SC-006: checks/documentation/provenance | Development checks and scope documentation pass; release provenance remains open |

At the historical M1 baseline, the full milestone still needed discovery/advertised auth flows (DEP-001/006), safe
updates (DEP-009), Namespace/Repository authoring and export fidelity (DEP-005),
Collection mutations (DEP-002), watch conformance (DEP-017), correlated waits (DEP-004)
and verified streaming claims (DEP-016), as applicable. File lookup then used
`file(namespace,name)`. The later alpha.9 profile supports the shipped normalized
`by` contract; current scoped progress is recorded below. No File list/write
operation is inferred from that selector change.

Before publication, DEP-013/ADR 0003 requires exact digest-bound producer/workflow/
source verification and tampering/wrong-identity/missing-evidence/offline-trust cases.
An ordinary local build does not close that gate. Linux/native-store/real HTTPS and
live-provider support must be validated before advertising those release guarantees.

Use `scripts/test-live.sh --help` for explicit opt-in fixture-only checks. It requires
an existing disposable `gs-m1-*` namespace and protected test credentials. It is not
part of default CI and never creates a commit or makes a live Git push.


## Published-image integration evidence

On 2026-10-29, `scripts/test-integration.sh` passed against the three published
`:latest` images, all labeled with source revision
`b1b26caa2ec7b0267ba3e74f50f592229b7e9592`:

| Image (`ghcr.io/gitstore-dev/`) | Resolved digest |
| --- | --- |
| `api` | `sha256:d333cd40d1dc2c240311381395f51562985a0530e199687707d4c74f94be9323` |
| `git-service` | `sha256:9dacabc1516ff747d5aba7b5fb352226c438fc385f6c264fb381081563d26a0e` |
| `controller-manager` | `sha256:678ccfc05a6bd4c678d67c343b7ee909ebaadc6d8d57fa85566b0778e22d23cf` |

Docker Desktop on the macOS arm64 host ran the isolated Linux containers. Bootstrap
used generated credentials, image-native key generation/controller enrollment, and
public GraphQL Namespace/Repository creation. Actual CLI resource checks and the
ignored image test passed, including a library-seeded Git repository, default/override
remote names, branch tracking, no-op sync, accepted push, and reclone verification.
Compose removed all project containers, volumes and its network after the run.

[Run instructions and coverage](../../../tests/integration/README.md) distinguish this local
image evidence from the Ubuntu GitHub-hosted workflow, which has not run in this session.
The image source revision differs from the M0 source baseline; this records exercised
compatibility and does not rebaseline the public contract or close release gates.


The published-image suite now reports six independent Git scenarios and 30 named
command cases rather than one combined Git test and an aggregated live script.
[The coverage table](../../../tests/integration/README.md) records which other CLI commands
run against images and which remain covered by controlled/local/native-store suites.
Each Git case owns a distinct server repository; command cases isolate configuration
and authored resources. A failure does not stop remaining cases or the other suite.

The expanded 36-case suite passed locally against the same published image digests
on 2026-10-29; project containers, volumes and network were removed afterward.


Automated-review regressions cover malformed GraphQL envelopes with empty errors
and absent data, valid null-data/error-only responses, unsupported versus genuine
post-replacement directory-sync errors, and final Git progress flushing. The progress
checks include a real CLI clone receiving a sideband message ending with a credential
prefix, while retaining complete-credential redaction and escape sanitization.
The local suite passes 46 Rust tests and 38 controlled CLI HTTP requests plus the
saved collection's two assertions. Native-store and image checks remain opt-in.

## Output v2 development acceptance, 2026-11-25

An isolated quickstart memdb stack used GitStore alpha.10 and the alpha.9 CLI
contract profile. Static-user login, namespace/repository creation and a pair
of CategoryTaxonomy creates from the `gitstore-data` Product Add-Ons branch
succeeded. Namespace reads and a one-item category page were inspected in table,
JSON and YAML; the page reported a next page and retained the sample's Unicode,
multiline body, hierarchy and numeric fields. A YAML numeric serialization
defect found during this check was corrected and the page was rechecked.

The categories were submitted through GraphQL in that run. Deletion of both
categories, repository and namespace returned
`TERMINATION_STARTED`; completion was not observed before the isolated stack
was stopped. Its volumes remain. This evidence is development acceptance only.

A separate stack was built from alpha.11 tag commit
`b9da925e3401b9d55713ff4620262a5c654b3740` because the corresponding image
tag was unavailable. Its API debug image had a test-only `gitctl` wrapper for
quickstart compatibility. Two unmodified namespace-free sample manifests were
committed in a disposable clone and pushed with Git; `gs repository sync` could
not bootstrap the empty branch and returned `NOT_FOUND` before submission. The
server admitted both categories and a one-item page was inspected in all three
formats, including `hasNextPage: true`, resolved hierarchy and Unicode body.
Deletion submissions were accepted and a subsequent namespace read returned
`NOT_FOUND`; the isolated containers were removed and their volumes retained.

On 2026-11-25, a fresh isolated stack from the same alpha.11 source verified
first-branch sync using the CLI. An empty clone received one committed sample
manifest; `gs repository sync` reported transport acceptance at revision
`1af034720b24cca892671fbdf3590ef3d7d3a039`, a second sync reported
`no-new-commit`, and a GraphQL read observed the category at that revision.
The local branch configuration remained unchanged. The disposable category,
repository and namespace were submitted for deletion; the namespace was then
observed absent. The stack was stopped with its volumes retained.

A separate two-manifest attempt reached alpha.11 receive-pack but failed with
`ResourceExhausted: decode delta entry`; a subsequent authenticated clone saw
an empty branch. This is a server-side pack validation limitation observed in
that fixture, not evidence that the two-manifest sync succeeded. The CLI reported
the submission as unknown and retained the local revision.

The same two-manifest commit was retried against a fresh isolated quickstart
stack using the locally fixed alpha.11 Git service. `gs repository sync`
reported accepted transport for revision
`77e3534a15a536a4951d4c9cfe9e4cf1a546f36e`; subsequent reads observed both
categories at that revision, with the parent/child path resolved. The Git
service fix resolves in-pack reference-delta bases through the quarantine
index while retaining the blob-size check. The disposable namespace was
observed absent after cleanup; test volumes were retained.

## Current Product schema behavior — 2026-12-08

The current keyed Product schema is the default for Product create/read/list/
delete and writable Markdown export in the alpha.12 context; no separate
Product opt-in is required. Product option keys, inline title/dataType and
keyed/titled values are preserved on input and full read/list output. The
source-bound API returned `context canceled` for nested option-value/status
fields in Product mutation responses, so Product create/delete mutation
selections return identity only. The latest lane proves option-bearing create
by subsequent full read/list fidelity.

The `gitstore-product-keyed-4b3641c2` profile is still required for Product
watches because alpha.12 journal/bookmark semantics differ. Typed non-Product
watches also remain gated to alpha.9 or this source-bound profile; they are not
enabled merely by selecting the alpha.12 CRUD context. M0 and alpha.9 server
schemas do not support the current keyed Product shape. The CLI does not
convert to legacy Product inputs or fall back to legacy queries. The
source-bound Product profile separately rejects ProductVariant reads because
its projection changed independently.

Earlier validation notes that required the keyed profile for Product CRUD or
said M0/alpha.12 *contexts* reject Product describe a superseded implementation.
Treat logs named `*-current-profile-final.log` as historical; the current-only
behavior and its evidence are recorded below.

Local verification on macOS 26.6.1 arm64 used Rust 1.96.0 and Docker Compose
v2.38.2. The Docker daemon was 29.9.3, Linux arm64; GitHub CI uses Docker
28.0.4 on Ubuntu x86_64, so these runs establish local behavior but not exact
daemon/platform equivalence.

| Command | Result |
| --- | --- |
| `cargo fmt --all -- --check` | Pass |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | Pass |
| `cargo test --workspace --locked` | Pass: all workspace test targets; no failures |
| `cargo build --workspace --locked` | Pass |
| `DOCKER_CONFIG="$PWD/target/docker-config-compose-2.38.2" TMPDIR="$PWD/target/test-tmp" scripts/test-integration.sh` | Pass: 7 Rust image tests (including File watch) and 31 CLI cases, including full current Product option create/read/list. CRUD uses alpha.12; the File-watch observer selects the source-bound watch profile. |
| `DOCKER_CONFIG="$PWD/target/docker-config-compose-2.38.2" TMPDIR="$PWD/target/test-tmp" scripts/test-integration.sh --alpha9` | Pass: 7 Rust image tests, 31 CLI cases (7 current-schema Product cases intentionally skipped), and 4 alpha.9 cases |
| `DOCKER_CONFIG="$PWD/target/docker-config-compose-2.38.2" TMPDIR="$PWD/target/test-tmp" GITSTORE_CI_API_IMAGE=gitstore-api:test-opa-startup-8d0ee4ee GITSTORE_CI_API_REVISION=8d0ee4eee3244e296a48c0b688223106e0a00c84 GITSTORE_IMAGE_RBAC_V2_ARCHIVE=/Users/julius.krah/Documents/GitHub/gitstore-data/dist/future-rbac-v2-check/seed.tar.gz scripts/test-integration.sh --seed-v2` | Pass: Product option cases, v2 CategoryTaxonomy interruption/resume, RBAC submission/readback and zero-change resume |

The moving-tag latest images all reported GitStore revision
`4b3641c237bab2eb1f358e602d8b01eefd121d6c`: API
`sha256:756b91656a234273fa20c4586c63d67a4b0ed803f50b874a028a136b3942efd0`,
Git service `sha256:3b03a53f5cfcbdc108d4295eef3b8a337df5b5e88ea76534f073b7ddd6c148fe`,
and controller `sha256:224266a9f59ca67e5ab864859be4fa5259e191c98c5bcedfbdee48c80b4653c8`.
The pinned alpha.9 lane used source revision
`68f8471edc947e417c98b6e8299a1367ab6b20da` and its checked-in image index.
The OPA API image was built from the independently verified GitStore #661
revision `8d0ee4eee3244e296a48c0b688223106e0a00c84`
(`sha256:5c3e6e117f796f4bbcc8272d7f9e0488f1dc471f80cd389ebb7117cd3a05d291`).
The isolated #661 worktree later advanced to `3d4355e9674d027dcec2baa6c26bbe72a9b4bb70`
with two contract-test-only changes; the API production source and Dockerfile
remain the tested `8d0ee4` revision. This run does not claim an image built
from `3d4355e9`.
Git service/controller images were the same latest digests above. The v2 RBAC
archive SHA-256 was
`1836d8903b4bbabff432c0050feb1c3db2378e084784871f2ab7c4b2357e2a4f`.

Detailed current runner output is retained under
`target/compose-2.38.2-latest-watch-profile-fix.log`,
`target/compose-2.38.2-alpha9-watch-profile-fix.log`, and
`target/compose-2.38.2-opa-seed-v2-clean-8d0ee4.log`. The earlier
`*-current-profile-final.log` runs are historical and are not the current
validation result. These successful local runs do not establish
GitHub-hosted CI or release qualification.
