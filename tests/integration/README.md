# Published-image integration checks

The moving-tag latest lane and OPA `--seed-v2` lane retain
`gitstore-alpha12-2026-11-26` for broader context capabilities and exercise Product
with the current keyed option schema without an extra Product profile. `--alpha9`
retains the pinned alpha.9 profile and explicitly skips unsupported Product cases.
Seed v1/v2 compatibility remains independent. The Product schema evidence is
source-bound, not inferred from a moving image tag. See the
[configuration profile evidence](../../runtime/profiles/product-keyed-4b3641c2-evidence.json).

`GITSTORE_SEED_ARCHIVES=/absolute/release-assets scripts/test-integration.sh --seed`
also exercises published v0.1.0 starter dry-run, bounded multi-push execution,
process interruption, resume and a zero-new-push rerun in a separate disposable
namespace. Download the starter archive from the data release first. This option
requires latest images with the alpha.12 namespace-inference contract and cannot
be combined with `--alpha9`. It reports submission/materialization separately from
unverified terminal admission and readiness. It is opt-in, not added to normal CI.

For the standalone v2 CategoryTaxonomy submission/resume check against published
images, run:

```sh
scripts/test-integration.sh --seed-v2-categories
```

This verifies an interrupted accepted batch, resume, a zero-push rerun, and
public CategoryTaxonomy readback. It does not exercise RBAC.

For the full v2 CategoryTaxonomy and RBAC check, build the GitStore API from a
clean worktree at the intended committed source revision, then run:

```sh
GITSTORE_SOURCE=/path/to/GitStore
GITSTORE_REVISION=71411280d91bbf422d558f16d2f5cdaa927af08d
GITSTORE_BUILD_TREE=/path/to/gitstore-cli/target/gitstore-api-build
GITSTORE_API_IMAGE=gitstore-api:test-71411280
git -C "$GITSTORE_SOURCE" fetch --no-tags origin main
git -C "$GITSTORE_SOURCE" worktree add --detach \
  "$GITSTORE_BUILD_TREE" "$GITSTORE_REVISION"
docker build -f "$GITSTORE_BUILD_TREE/docker/api.Dockerfile" \
  --build-arg "GIT_REVISION=$GITSTORE_REVISION" \
  -t "$GITSTORE_API_IMAGE" "$GITSTORE_BUILD_TREE"
cargo build --locked -p gs
GITSTORE_CI_API_IMAGE="$GITSTORE_API_IMAGE" \
GITSTORE_CI_API_REVISION="$GITSTORE_REVISION" \
GITSTORE_IMAGE_RBAC_V2_ARCHIVE=/absolute/path/to/reviewed-v2-rbac.tar.gz \
scripts/test-integration.sh --seed-v2
```

The runner uses the built API image and published latest Git-service/controller
images. It selects OPA, enables dynamic writes, and bootstraps the synthetic
`admin` subject; credentials, Compose project, repositories and volumes are
isolated to the run. It interrupts the v2 CategoryTaxonomy starter after an
accepted Git batch, resumes and verifies the public category inventory, then
imports the reviewed RBAC archive with an exact operator Group attestation and
verifies public Role/RoleBinding reads and a zero-change resume. The archive is
a local validation fixture, not a published release artifact; its expected
digest is `sha256:1836d8903b4bbabff432c0050feb1c3db2378e084784871f2ab7c4b2357e2a4f`.
The published `rbac:0.2.0-demo` tag is a legacy v1 package. Group existence or
membership is never inferred or claimed. If the new namespace's system
repository has no branch, the test initializes an empty `main` commit through
public Git using libgit2; this creates no RBAC resources or Groups.

Run from the repository root with Python 3, Docker Compose v2, the pinned Rust
toolchain, and access to public GHCR images:

```sh
cargo build --locked -p gs
scripts/test-integration.sh
```

For the pinned shipped alpha.9 capability lane:

```sh
scripts/test-integration.sh --alpha9
```

This selects [exact image index digests](alpha9-images.json), refuses a source
revision label mismatch before startup and routes CLI GraphQL/typed watches
through a disposable `/gitstore/admin/graphql` loopback prefix proxy. The current
CI matrix runs this separately from the moving-tag lane. It reports seven Rust
Git/File tests, 31 Python command cases (seven Product cases are skipped because
the pinned alpha.9 API has the unsupported legacy Product schema), and four
alpha.9-specific cases with per-kind subcases. The moving-tag lane runs all 38
Rust/Python cases, including option-bearing Product create followed by full read/list
fidelity. Product create/delete mutation responses return identity only because the
source-bound API cancels nested option-value/status fields in those payloads.

The File fixture is authored/admitted over public Git with libgit2, then read by
name and ID without namespace selection and observed on its typed watch.
Alpha.9 cases cover exact Namespace/Repository create, hydrated reads,
Category writable export fidelity, four per-kind bootstrap bookmarks,
three API-authored ADDED streams, explicit static-user login/refresh/consumed-token
replay/logout, and revoked-session reconnect refusal without checkpoint mutation.
Each auth case owns a separate protected-file session and never revokes the shared
bootstrap identity. Existing watch sockets remained open at the 200 ms post-logout
observation point; only reconnect rejection is asserted. Controlled socket-fault,
expiry/backpressure and persistence-failure coverage remains in the Rust suites.

These are memdb/static-users/loopback checks. Native OS credential stores,
external OIDC/HTTPS and package/native-host support need their own receipts.
See [current evidence](../../docs/contributing/validation/release-qualification.md).
The older checkpoint description below retains its original 36-case scope; its
statements about planned login/watch/export do not describe the alpha.9 increment.

The [CI workflow](../../.github/workflows/ci-integration.yml) runs this target on
relevant pushes and pull requests to main and on manual dispatch. It always pulls
`ghcr.io/gitstore-dev/{api,git-service,controller-manager}:latest` and prints their
resolved digests and source revision labels. A moving tag failure is a compatibility
signal; use the logged digests to identify the tested images.

The stack uses Compose, memdb, random loopback ports, a unique project name, generated
admin credentials, and disposable volumes. Image-native `gitctl` generates user and
signing material and enrolls the controller service account before controller startup.
The bootstrap follows GitStore CI and `gitstore-dev/quickstart`, using the current
cluster-scoped service-account enrollment interface. No sibling checkout is required.
The published Git service image is scratch-based and has no shell or probe utilities;
the latest-image overlay gates API startup on a pinned Alpine sidecar's TCP readiness
probe for port 50051. This confirms the listener is reachable, not gRPC health or
application-level readiness.
Runtime secrets stay in protected temporary files or project volumes, never command
arguments or committed fixtures. Failure diagnostics include redacted service logs.
The runner removes its containers, network, volumes, and temporary files on exit.

Fixture provisioning uses public GraphQL. The single narrowly retried mutation error
is the documented pre-admission rejection while the namespace system repository is
unavailable. Other mutation errors fail without retries. Repository storage is checked
through authenticated public Git before tests start.

The runner reports **38 individually named tests**: seven Cargo tests in
`crates/gs/tests/images.rs` and 31 Python `unittest` cases in
`scripts/test_image_commands.py`. Both suites run even if one fails, and cases within
each suite continue after failures. Names and tracebacks identify the failing command
or Git scenario directly in the CI log. To rerun one case while debugging an already
provisioned target, use Cargo's test-name filter or Python's unittest `-k` filter with
the runner's explicit fixture environment; the normal script owns stack cleanup.

| Command family | Published-image checks |
| --- | --- |
| `context list/show/use`, `config validate` | Each command has a separate case with temporary config |
| `auth status/token/switch` | Protected-file status, explicit raw token output, local account selection |
| `api graphql` | Typed scalar variable query, complete request envelopes for fixtures, rejected invalid credential |
| `read` | Namespace/Repository, Product/Category by name and ID, exact Unicode/trailing-newline body preservation; missing Collection and File responses |
| `list` | Namespace, Repository, Product, Category, Collection; page bound and pageInfo assertions |
| `create` | Separate Product and Category cases; server-returned resource identity and body |
| `delete` | Product/Category by name and ID; disposable Namespace/Repository by ID |
| `repository clone` | Default remote/branch tracking and explicit remote override |
| `repository sync` | No-op, accepted push/reclone, dirty worktree preservation, divergent history preservation |

Each Git case provisions and seeds its own remote repository through public GraphQL
and public Git, using libgit2. No case relies on another case's writes or execution
order. Product/Category cases create unique resources and clean up only their own
server-returned IDs. CLI processes have no Git executable on PATH. Namespace and
Repository creation here is explicit GraphQL fixture setup, not a claim that the
high-level `gs create` commands support those kinds.

`auth logout` and native OS-store behavior remain in the local/native-store suites;
the image target never opens the host credential store. Successful Collection/File
reads retain controlled-fixture coverage: this target currently checks a Collection
`NOT_FOUND` error and File not-found response, not successful object hydration.
Login/refresh, updates, watches, discovery and waits retain their existing unsupported
behavior and separate gate tests; this target does not enable gated functionality.
The caller-provisioned opt-in `scripts/test-live.sh` remains available separately.

This target checks the memdb stack over loopback HTTP. It does not establish external
provider, HTTPS, native credential-store, admission/readiness correlation, or full M1
release support. Default `cargo test` skips the six image tests; only this runner provisions
its required disposable installation.

The alpha.9 fixture uses `api.admin_port`/`api.storefront_port`, the Admin
`/admin/graphql` path for bootstrap and controller calls, and the explicit
`gitstore-alpha9-2026-11-05` CLI contract profile. It uses fresh memdb volumes;
this does not validate upgrades of the daemon's retained Scylla schema.
