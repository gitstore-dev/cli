# Seed demo categories

This source increment adds `gs seed`; it is not in an already published CLI
release. It defaults to the shared [v0.2.0 data release](https://github.com/gitstore-dev/data/releases/tag/v0.2.0)
category starter bundle. The prior category-specific v1 reader remains
available when a v1 package or archive is explicitly selected. Neither format
requires a daemon or external Git/ORAS/Python executable. Data and executable
helpers are never embedded in the CLI or core services.

For v1 and category-only v2 target reads/submission, use a provisioned, empty
repository and a namespace containing no categories. Configure the independent
public GraphQL and Git endpoints and credentials as in
[configuration](configuration.md). The target must implement an explicitly selected
alpha.12-capable profile (`gitstore-alpha12-2026-11-26`), including
repository-scoped namespace inference.
Setting a profile is an operator assertion about that deployment, not automatic
server capability discovery or an upgrade.

Preview target identity, artifact digests, counts, conflicts and batch boundaries:

```sh
gs --context demo --namespace demo --repository catalog --ref main seed \
  --package ghcr.io/gitstore-dev/data:0.1.0-starter \
  --author-name 'Demo Operator' --author-email 'operator@example.com' \
  --dry-run -o json
```

For a partial local-only v2 plan, no target selectors, author identity,
GitStore credentials, target identity, authorization, conflicts, or deployment
qualification are checked:

```sh
gs --context demo seed --dry-run -o json
```

**The v2 category starter is the default:** 266 categories across Gift Cards,
Luggage & Bags and Media. The default source is
`ghcr.io/gitstore-dev/category:0.2.0-starter`, downloaded on demand using a
native Rust OCI client over HTTPS. The reviewed starter manifest digest is
`sha256:a7bc8853a68f616730422bc1b571046c3f7c589f5e358e60342c784a5569bc3d`;
the archive digest is
`sha256:fe38f3b74f568421520e26d434f39023bef82946e09c93097fafdbb78371427a`.
These are separate pins. A digest establishes content integrity against its
trust anchor, not publisher identity or provenance. Catalog credentials are
never sent to the registry or redirects.

The v2 envelope declares its selection and resource inventory. The reader
validates the envelope, bytes, checksums, paths, dependencies and supported
resource profiles before target writes; bundle content is data-only and is
never executed. category packages use the v1 seed-owned Git workspace, target
reads, exact conflict checks, durable receipts and resume reconciliation. This
path requires a selected alpha.12-capable contract profile; deployment qualification
and terminal admission/readiness remain unverified. Use `--package` to select
another v2 release, such as the category full package.

V2 Role/RoleBinding packages use the public GraphQL query and create operations,
under the server's authorization for each request. RBAC-only imports require a
selected GraphQL context and namespace, not Git selectors or a Git identity; the
selected profile must satisfy the seed command's alpha.12 capability gate. Before
any writes, each distinct
`requirements.groups` identifier must be acknowledged exactly once with
`--attest-group <identifier>`; repeat the flag for multiple groups. This is an
operator assertion (`operator-attested-not-server-verified`), not a claim that
the server verified group existence, provider mapping or membership. The CLI
never creates or enrolls groups, and does not use `Actor.groups` or hypothetical
AccessReview groups as membership evidence.

Roles are created before dependent RoleBindings. The CLI reports existing
RoleBindings that refer to imported Roles, but this read is not atomic with
Role creation; concurrent unresolved bindings may begin matching. A protected
per-resource receipt supports resume, public readback and partial progress.
Same-name mismatches fail. A known definite rejection can be retried only when
a successful public read confirms the resource is absent; forbidden or failed
reads are not evidence of absence. Uncertain mutations are reconciled by reads
and are never blindly retried. RBAC outcomes distinguish server acceptance and
public observation from unverified admission/readiness. This does not claim
all deployments expose or support the selected public operations.

V2 acquisition, bundle validation, category and RBAC submission/resume, and a
local plan-only dry-run are implemented. The v2 `--dry-run` reports verified
resource inventory, digests, dependencies, and bounded batches without querying
GitStore or creating a receipt. It explicitly reports
`previewCompleteness: partial-local-only` and `importSafety: not-established`;
target identity, authorization, conflicts, deployment, capability, identity
binding and permission review are not checked. It does not report conflicts as
clear, imply a safe import, or claim groups as caller membership. Do not
treat artifact validation or a local plan as target qualification. JSON/YAML
include full resource and batch details up to 16 MiB; table output gives a
bounded summary.

The existing v1 reader and reviewed v0.1.0 pins remain usable explicitly. Select
`ghcr.io/gitstore-dev/data:0.1.0-starter` with `--package`, or use
`ghcr.io/gitstore-dev/data:0.1.0-full` with `--selection full`. With `--archive`,
the validated envelope detects v1 versus v2; for a v1 full archive, also pass
`--selection full`. A digest check does not independently authenticate the
publisher. Do not rely on mutable `latest` aliases as trust anchors.

## Registry and offline acquisition

Select a registry mirror or an explicit immutable OCI reference with `--package`:

```sh
gs --context demo --namespace demo --repository catalog --ref main seed \
  --package registry.example/demo/categories:0.1.0-starter \
  --author-name 'Demo Operator' --author-email 'operator@example.com' \
  --dry-run -o json
```

For the default v2 starter, the manifest must match its reviewed digest. Other
approved artifacts require `--expected-manifest-digest sha256:<approved-digest>`
or an explicit `registry/repository@sha256:<approved-digest>` reference. The
reader validates the v1 or v2 envelope and its declared selection rather than
assuming a format from the dataset name. The tag is resolved once and compared
with its trust anchor. Resume fetches the immutable digest, so moving a tag
cannot change an interrupted import. The v2 dry-run is a local plan only; actual
category submission/resume performs target reads and conflict checks.

Registry access is anonymous unless `--registry-credentials /absolute/credentials.json`
is explicitly supplied. This is an opt-in protected-file input, not a credential
store or a login command. Use an owned 0600 JSON file with this shape:

```json
{"registry":"https://registry.example","account":"seed-reader","username":"seed-reader","password":"<registry-password>"}
```

Use `token` instead of `username`/`password` for an existing registry bearer token.
The origin must match exactly, including scheme and port. A separate token-service
origin requires `--registry-token-origin https://auth.example`. Neither Docker
configuration/helpers nor GitStore credentials are adopted. Credentials are removed
on cross-origin blob redirects; token calls cannot leave explicitly approved origins.
`--registry-allow-loopback-http` is an explicit disposable-fixture exception restricted
to literal loopback/localhost; other registry access requires verified HTTPS.

`--cache-dir "$HOME/demo-seed-cache"` opts into a private, locked, digest-addressed
cache (maximum eight content files/256 MiB). Without it downloads use temporary
staging. Add `--offline` to use only verified cached content, with no registry
requests. This makes acquisition offline; GitStore preflight and seeding still
need its public endpoints. Cache exhaustion, unknown files, unsafe permissions or
tampering fail without deleting existing data; select a fresh cache directory.
Cache entries contain no credentials or extracted trees. Interrupted downloads
restart; incomplete cache publication is not treated as verified content.

`--archive /absolute/selection.tar.gz` accepts the v1 or v2 data archive; the
validated envelope determines the format. Other approved local archives require
`--expected-archive-digest`. Content identity is the archive SHA-256. A
standalone custom archive cannot prove an OCI manifest identity, so that field
is absent/null; use the verified OCI cache to resume an OCI-based receipt
offline. The reviewed v0.1.0 archive/manifest pairing remains available for
explicit v1 compatibility. No external ORAS/Git/Python is required.

**Working v2 category submission:** the default v2 starter is executable when
the selected target satisfies the alpha.12 capability contract. Use an absolute state
directory under an existing owned parent:

```sh
gs --context demo --namespace demo --repository catalog --ref main seed \
  --author-name 'Demo Operator' --author-email 'operator@example.com' \
  --state-dir "$HOME/demo-seed-v2" -o json
```

RBAC-only package submissions instead use the selected GraphQL context and
namespace; omit repository/ref and author flags. Supply one exact
`--attest-group 'NAME'` for every distinct `requirements.groups` entry. For
example, a package requiring `system:group:readers` needs:

```sh
gs --context demo --namespace demo seed --package "$RBAC_PACKAGE" \
  --state-dir "$HOME/demo-seed-rbac" \
  --attest-group 'system:group:readers' -o json
```

Replace `RBAC_PACKAGE` with an approved package reference. The acknowledgement
is explicitly unverified; it does not prove that the Group exists, is trusted
by the configured provider, or grants membership. Mixed category/RBAC packages
also require Git repository/ref and author settings for their category phase;
the category receipt completes before RBAC mutations begin.

For an explicit legacy v1 import, select
`--package ghcr.io/gitstore-dev/data:0.1.0-starter`.

The private directory (0700), receipt (0600) and exclusive local lock retain
planned Git commits, target/account/artifact/author binding and observed resource
UIDs, without credentials. Each separate fast-forward push adds at most 100
resources and 4 MiB by default. `--batch-size` accepts 1–500; `--batch-bytes`
accepts 1–8 MiB. Parents are observed in earlier pushes before their children
are submitted. V1 and v2 include verified license notices in the first batch;
v2 also rechecks each notice digest before committing. Git identity must be
explicit; ambient Git/CI identity is never adopted. Ordinary repository sync
keeps its no-commit/no-rewrite contract; only the seed-owned workspace creates
commits.

After interruption, repeat **the same arguments** with `--resume`. Increasing
`--timeout` or supplying the same archive bytes at another local path is allowed.
The remote branch is reconciled with the saved plan under current authorization:
acceptance with a lost reply advances the prefix without blindly pushing again.
Foreign ref edits/rewinds, collisions, changed target/account/digest/author/batch
settings, unsafe receipts and changed resource UIDs stop the import. Keep the
state directory until you no longer need resume/revalidation evidence.

The v2 category full artifact can be selected with
`--selection full` (default registry reference) or an explicit
`--package ghcr.io/gitstore-dev/category:0.2.0-full`. It contains 64,292
categories and 26 roots. Dry-run produces a local resource/batch plan; target
submission uses the generic category-only path when the bundle has no group
requirements. This is not full-taxonomy ingestion performance qualification.
For explicit v1 compatibility, select
`--package ghcr.io/gitstore-dev/data:0.1.0-full --selection full`. The v1 full
import is bounded functionality, not full-taxonomy ingestion performance
qualification or a development-provider HA requirement. The command deadline
defaults to five minutes. For offline v1 acquisition, add
`--archive /absolute/selection.tar.gz`; it must match the appropriate pinned or
operator-approved digest.
Interrupted downloads restart in fresh bounded staging; persistent caching is opt-in.
No remote writes precede the durable plan. After acquisition failure, rerun the
initial command. If a partial state directory has files but no receipt, preserve
it and select a fresh empty directory. A completed receipt remains resumable.

## Interpret results

V1 imports and v2 imports/previews use the normal `SeedResult` envelope;
progress goes to stderr. RBAC results include exact operator group
acknowledgements, pre-existing RoleBinding names and per-resource statuses.
Errors include structured partial progress; a mutation in `mutation-in-progress`
state is reconciled by reads and never retried automatically. A v2 local
dry-run reports `submission: not-submitted`,
`previewCompleteness: partial-local-only`, `importSafety: not-established`,
and `targetComparison: not-performed`. For submitted category v2 packages,
`submission: accepted` means Git accepted the planned ref updates.
`materialization: observed` means public categories match their expected source
revision, desired content and retained UID; v2 also verifies supplied labels
and annotations. This observation gates dependent
batches. It is not a terminal admission report. `admission` and `readiness` remain
`unverified`, including exact reruns with `newPushes: 0`. Reads use at most ten
resource aliases per request and bounded exponential backoff for throttling or
transient transport failures, respecting `Retry-After` and the command deadline.
Git writes are never blindly retried.

`--wait=none` is the supported default. Admission/ready waits fail before reads or
writes: durable report/attempt and correlated readiness contracts remain upstream
prerequisites ([#501](https://github.com/gitstore-dev/GitStore/issues/501),
[design #603](https://github.com/gitstore-dev/GitStore/pull/603)). Human server
progress is never parsed as durable evidence. Missing public materialization may
mean delayed/failed admission or lost datastore state; retain the receipt and
recover the installation or select a fresh target. A matching Git tree after a
memdb reset is insufficient. No silent replay or whole-import rollback is offered;
earlier accepted batches remain on failure.

See the [command contract](contracts/seed.md) and
[acquisition verification record](contributing/validation/seed-oci.md).
Durable admission integration remains [seed #59](https://github.com/gitstore-dev/cli/issues/59).
