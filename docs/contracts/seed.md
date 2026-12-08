# Seed command contract

`gs seed` defaults to the v2 category starter bundle
`ghcr.io/gitstore-dev/category:0.2.0-starter` (266 categories), using public Git
and GraphQL without a daemon or external Git/ORAS executable. The existing
`--package` and `--archive` inputs accept v1 and v2; format detection uses the
strictly validated bundle envelope, not dataset-name allowlists. When no
package/archive is specified, `--selection starter|full` chooses the v2
category starter/full default reference. An explicit v2 bundle supplies its
selection in the validated envelope; v1 full remains explicitly selected with
`--selection full`. The default v2 starter manifest is pinned to the reviewed
`sha256:a7bc8853a68f616730422bc1b571046c3f7c589f5e358e60342c784a5569bc3d`;
its archive is separately pinned to
`sha256:fe38f3b74f568421520e26d434f39023bef82946e09c93097fafdbb78371427a`.
Archive and manifest digests are distinct trust anchors. Digest checks establish
integrity against those anchors, not publisher identity or signature validity.
They do not prove compatibility with a deployed GitStore target.

The v2 reader validates CategoryTaxonomy, Role and RoleBinding profiles within
the bundle contract's limits. Category-only packages continue through the
seed-owned Git workspace and protected receipt. They require an explicitly selected alpha.12-capable contract profile
(`gitstore-alpha12-2026-11-26`), exact GraphQL repository identity,
branch-prefix and namespace checks, and server authorization of each Git push.
The profile is operator-selected, not discovered from the deployment.
GraphQL identity and the independently configured Git endpoint are not
cryptographically bound. Each batch is observed through public category reads
before dependent batches proceed.

V2 Role/RoleBinding packages use the public GraphQL `role`, `roleBinding`,
`roleBindings`, `createRole` and `createRoleBinding` operations. The released
alpha.12 schema has these operations at immutable source revision
[`66d9b3c13eacbed1b8487c8d4c6b0173b4cbcad2`](https://github.com/gitstore-dev/GitStore/blob/66d9b3c13eacbed1b8487c8d4c6b0173b4cbcad2/shared/schemas/admin/rbac.graphqls).
The CLI probes the selected deployment through those public reads and lets
server authorization govern each request; it does not add a generic capability
profile or claim compatibility with every deployment. RBAC-only imports still
require the seed command's alpha.12-capable profile and a selected GraphQL
context/namespace, but need no Git selectors.

Every distinct identifier in `requirements.groups` must be acknowledged
exactly once with repeatable `--attest-group <identifier>` options before any
write. The result labels this `operator-attested-not-server-verified`; the
operator is asserting that the existing group mapping and membership were
reviewed. The CLI does not discover, create or enroll Groups, infer caller
membership, or claim server verification. `Actor.groups` is profile data for a
selected actor, not a Group catalog or proof of caller identity. Explicit
`accessReview` groups are hypothetical and are not used as membership evidence.
Public RBAC mutations authorize each request as the actual authenticated
GraphQL principal.

Roles are submitted before dependent RoleBindings. Before the first write, the
CLI lists RoleBindings in the target namespace and records existing bindings
that refer to each imported Role. This is informational, not an atomic guard:
Role creation follows normal GitStore semantics, and a concurrently created
unresolved binding may begin matching. The result and any partial-error
progress report that caveat and the pre-existing names.

RBAC execution uses a separate protected `rbac-v2` receipt. It records
per-resource states before mutations, observes exact public readback and
resumes without blindly retrying uncertain mutations. A definite mutation
rejection can be retried on resume only after a successful public read
authoritatively confirms absence; a forbidden or failed read is not evidence
of absence. Existing matching resources are reported; same-name differences
stop the import. An unresolved mutation remains uncertain until a public read
reconciles it. Transport acceptance and public readback do not establish
terminal admission or readiness. Mixed bundles complete category submission
before RBAC submission; failures preserve both receipts and return
machine-readable partial progress.
The RBAC mutation resolver authorizes each write against its actual request
principal. No claim is made that GraphQL and Git identities are bound.

The bundle's `requirements.groups` are generic subject identifiers, not a
caller-membership claim or a dataset-specific allowlist. Do not normalize
their case, create groups, infer permissions from their names, or treat a
supplied `accessReview` group set as trusted membership evidence. CLI v2
bundle validation accepts `requirements.groups` and `RoleBinding` Group subjects
accept any UTF-8 identifier up to 256 bytes without control characters whose
Unicode-trimmed value is nonempty; this is only a blank check, and the CLI
preserves the identifier verbatim. It does not apply the provider-specific
directory validation rules below. At merged GitStore revision
[`682c9e0801ad0b8fa448399244be78e266923936`](https://github.com/gitstore-dev/GitStore/tree/682c9e0801ad0b8fa448399244be78e266923936),
the exact, case-sensitive synthesized subjects are `system:authenticated`,
`system:unauthenticated`, `system:staff`, `system:customers`, and
`system:serviceaccounts`. Directory-provided Kratos groups use
`system:group:<name>`; for example, `demo-readers` does not match
`system:group:demo-readers`. At that revision, principal normalization adds
`system:authenticated` for non-anonymous principals and
`system:unauthenticated` only for anonymous principals. `system:staff` and
`system:customers` require a valid, active, group-capable directory profile.
`system:serviceaccounts` is not guaranteed for every service-account
authentication: enrichment restores it only when the principal UID matches a
valid, group-capable service-account profile. For Kratos, Staff and
ServiceAccount ordinary memberships come from `metadata_admin.groups`, while
Customer membership comes from configured `customer_groups` instead of
per-identity metadata; invalid Customer metadata can still prevent profile
construction. Kratos skips raw values beginning with exact lowercase
`system:` before ordinary-name validation. Remaining values must be nonempty,
unpadded, control-free, and at most 256 bytes; the raw list is limited to 128
and exact case-sensitive duplicates collapse before adding `system:group:`.
Names are not case-folded or Unicode-normalized. Other directory providers
have their own trust boundary. Kratos provider/issuer mappings and
authorization matching are exact and case-sensitive. Effective principal
validation has separate limits (at most 256 groups; each full name must be
valid UTF-8, nonempty, control-free, and at most 256 bytes); profile generation
alone does not establish that a set passes those limits. Merged-source binding
validation accepts other bounded valid group names too; this list is not an
allowlist. See GitStore's merged
[standard group contract v1](https://github.com/gitstore-dev/GitStore/blob/682c9e0801ad0b8fa448399244be78e266923936/docs/authorization-groups-v1.md)
for the source of record.

In the merged source, AccessReview with omitted groups resolves trusted target
profile groups for ordinary and ServiceAccount targets, but special `anon`
and `system:api` subjects bypass that lookup. This is not a general principal
discovery mechanism or deployment-readiness proof. `rbac-local` also has a
pre-existing trusted `system:masters` bypass, which is not one of the
synthesized identities and is separate from binding group names. These are
merged-source semantics, not proof that a deployed target implements them, and
they are not universal CLI validation rules.

V2 acquisition and bundle validation do not imply target execution support.
V2 `--dry-run` is an intentionally partial, local-only plan. It does not query
GraphQL or Git, create a receipt, compare target conflicts, check target
identity, authorization, capability, deployment qualification or bind Git and
GraphQL identities. Its output explicitly reports
`previewCompleteness: partial-local-only` and `importSafety: not-established`;
it must not be interpreted as a safe-to-import result. It does not claim
declared groups are caller membership. An unqualified invocation still
defaults to the v2 starter and does not fall back to v1. JSON/YAML include full
resource and batch details up to 16 MiB; table output gives a bounded summary.

The v1 category reader and reviewed v0.1.0 trust pins remain available only
when explicitly selecting a v1 package/archive. Use `--package
ghcr.io/gitstore-dev/data:0.1.0-starter` for the starter or combine its full
package with `--selection full`. With `--archive`, the validated envelope
determines whether the input is v1 or v2; `--selection starter|full` remains the
v1 selection control. Other tagged artifacts require an approved
`--expected-manifest-digest`; local archives use `--expected-archive-digest`.
Unknown formats, capabilities, APIs and selections fail before writes.

On a cache miss, a tag is resolved once and compared with the trusted digest,
and the manifest, empty config and single layer are verified before extraction.
Resume fetches the immutable digest; it never follows a moved tag. Archive-only
inputs report a manifest identity only for the reviewed release, where the
archive/manifest pairing is pinned. Content identity is the archive SHA-256.

Registry authentication is anonymous by default. Explicit
`--registry-credentials FILE` consumes protected JSON containing `registry`
(exact URL origin), `account`, and either `username`/`password` or `token`.
No Docker config, credential helpers, GitStore tokens or daemon are consulted.
A separate authentication origin must be explicitly permitted with
`--registry-token-origin URL`. HTTPS is required; the explicit fixture option
`--registry-allow-loopback-http` permits only literal loopback/localhost HTTP.
Credentials are not forwarded across download redirects or to unapproved token
services. Errors do not expose URLs, response bodies, credentials or signed queries.

`--cache-dir` opts into an absolute owned 0700 directory with an exclusive lock,
atomic 0600 digest-addressed entries, at most eight content files and 256 MiB.
Existing unknown files are preserved and rejected. Cache use re-verifies bytes;
no tag mappings, credentials or extraction trees are retained. Exhaustion fails
without eviction. `--offline` requires this cache or `--archive` and makes no
registry requests; it does not turn the seed command's target checks offline.
Cache hits prove content identity, not current registry authorization.
Staging remains temporary and bounded without a cache. Downloads have one shared
deadline, at most one in flight, 32 HTTP exchanges, at most three redirects per
request, 1 MiB per metadata response and 128 MiB per archive. Interrupted downloads leave no completed cache
entry; retry uses a fresh temporary file. No executable package content runs.

V1 and v2 category submission inputs are a selected context, namespace,
repository and branch plus explicit `--author-name` and `--author-email`.
V2 RBAC-only imports require a selected GraphQL context and namespace, an
absolute `--state-dir`, and exact `--attest-group` acknowledgements for every
required Group; they do not require Git selectors or author identity.
V2 local planning needs only a selected CLI context and bundle source.
`--state-dir` and `--resume` support v1, v2 category and v2 RBAC receipts;
`--dry-run` supports v1 target-read preview or a partial v2 local plan.
`--batch-size` (default 100, max 500), and `--batch-bytes` (default
4 MiB, max 8 MiB). Each accepted push contains at most one bounded batch.
Namespace-free source bytes and parent-first inventory order are preserved.
Parents are placed in earlier pushes and observed before children are submitted.
Resource reads use at most ten aliases (alpha.12 defaults: 20 roots/30 aliases),
with bounded read-only backoff; ordinary commands retain their existing policy.

Only the explicit alpha.12 target contract profile is eligible. Operators must
verify the selected deployment implements that profile, including repository
namespace inference. This is an operator-selected compatibility contract, not
automatic capability discovery. Unknown profiles fail before writes.

Initially the selected branch must be absent in an empty repository or have an
empty tree, and the namespace must contain no categories. Resume requires the
same protected receipt, target, artifact, identity, author and plan; the remote
must be exactly a known planned prefix. Foreign edits and resource collisions
fail. No existing content is adopted or overwritten. Current Git credentials
are checked on every fetch/push and GraphQL authorization on every read.

Persist planned commit IDs before pushing. Fetch/reconcile after interruption:
an accepted commit with a lost reply advances the known prefix without pushing
it again. Verify publicly materialized category UID, source revision and desired
content before advancing dependencies. Receipt UIDs prevent a datastore reset
from being mistaken for completion. Missing materialization is pending or lost
state; without public replay/report support, require recovery or a fresh target.

`--wait=none` is the only supported mode and the default. Outcomes always separate
Git submission, observed resource materialization, unverified terminal admission
and unverified controller readiness. #501/#603's durable reports and admission
waits are unavailable; reject admission/ready waits before downloading or writing.
Never parse human Git progress as admission evidence. Earlier accepted batches
remain; no whole-import rollback is promised. Exact reruns do not claim admitted
or ready no-ops. All stdout formats use the v2 `SeedResult` envelope; progress goes
to stderr. Failures retain the protected receipt and any known submitted revision.

For v1, dry-run acquires/verifies content, reads the target and reports exact
digest, counts, identity, conflicts and batch boundaries, with no remote writes
or receipt/worktree changes. V2 dry-run reports only verified package inventory,
per-resource digests/dependencies and bounded batch boundaries; target comparison
is explicitly not performed. It is partial, does not establish import safety,
and creates no receipt or state directory or GitStore requests. Actual v2
category submission performs the v1-style target reads, exact conflict checks
and durable Git receipt workflow. RBAC writes use public GraphQL reads,
mutations, exact conflict checks and a separate resumable receipt; required
Groups remain operator-attested and unverified. Downloads and extraction use owned, bounded
staging; no scripts, hooks, media, LFS or executable package content are
permitted.
