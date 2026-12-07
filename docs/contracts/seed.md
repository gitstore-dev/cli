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
the bundle contract's limits. Category-only packages with no declared
`requirements.groups` can be submitted and resumed using the seed-owned Git
workspace and protected receipt. They require the explicitly selected alpha.12
contract profile, exact GraphQL repository identity, branch-prefix and namespace
checks, and server authorization of each Git push. The alpha.12 profile is
operator-selected, not discovered from the deployment. GraphQL identity and
the independently configured Git endpoint are not cryptographically bound.
Each batch is observed through public category reads before dependent batches
proceed. This is not deployment qualification; admission and readiness remain
unverified.

Role and RoleBinding resources, or any package with nonempty
`requirements.groups`, remain fail-closed before writes. This is not a claim
that the CLI must prove the caller belongs to a bundle-required group: public
RBAC mutations authorize each request as the actual authenticated principal.
The unresolved prerequisite is target-side resolution of RoleBinding
subjects. The public API has no authoritative, complete query that verifies an
arbitrary Group subject exists, maps through a trusted identity provider and
has the membership required by the bundle. `Actor.groups` is profile data for
the selected actor, not a Group catalog or proof of the caller's identity.
`accessReview` with omitted groups resolves a selected actor's trusted profile;
explicitly supplied groups are hypothetical. Neither proves Group subject
resolution. The CLI has no RBAC conflict/readback/receipt path. Creating a
Role can activate existing unresolved RoleBindings, so Role-only packages
need more than a client-side conflict query: the mutation must atomically
reject unresolved bindings that reference the Role. No RBAC writes are
attempted.

The released alpha.12 public schema already exposes `roles`,
`roleBindings`, `createRole` and `createRoleBinding` at immutable source
revision
[`66d9b3c13eacbed1b8487b8c4d6b0173b4cbcad2`](https://github.com/gitstore-dev/GitStore/blob/66d9b3c13eacbed1b8487b8c4d6b0173b4cbcad2/shared/schemas/admin/rbac.graphqls).
The CLI need not add a generic RBAC capability profile to try those public
operations; an unsupported-field or authorization error from a preflight query
can fail before a mutation. That does not close the Role activation race:
`createRole` does not accept a client-supplied policy revision or reject
unresolved RoleBindings as part of its conditional write.

The minimum upstream prerequisite is an authoritative Group-subject
resolution result (trusted provider mapping, effective membership evidence and
completeness/revision semantics), plus an atomic Role-create guard for
unresolved bindings (or rejection of bindings whose Role does not yet exist).
The CLI can then use the existing public mutations, rely on their per-request
authorization, and re-read after conflicts. A self-principal endpoint or
generic capability profile is not a substitute for these invariants.

An operator-declared Group could only replace server resolution if the seed
contract explicitly permits unverified operator attestations. The CLI would
need an exact acknowledgement for every required Group, report
`operator-attested-not-server-verified`, and warn that identity-provider
mapping and membership are not checked. The current approved contract remains
fail-closed; the CLI does not implement this override or enroll groups.
At GitStore source revision
[`3776562a35bca3c1a79ae18570d5c55ec8150b92`](https://github.com/gitstore-dev/GitStore/tree/3776562a35bca3c1a79ae18570d5c55ec8150b92),
the mutation resolver authorizes each write against the request principal;
`accessReview` remains reviewer-authorized. The public user schema exposes
actor lookup, not a current-caller or Group-resolution operation. This source
snapshot is not a deployed-release support claim.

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
V2 local planning needs only a selected CLI context and bundle source; it does not
use target selectors, author identity, or target credentials.
`--state-dir` is for v1 and category-only v2 execution; `--dry-run` supports v1
target-read preview or a partial v2 local plan; `--resume` supports v1 and
category-only v2 receipts, but not RBAC v2,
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
category-only submission performs the v1-style target reads, exact conflict
checks and durable receipt workflow; it does not submit RBAC resources or
packages with group requirements. Downloads and extraction use owned, bounded
staging; no scripts, hooks, media, LFS or executable package content are
permitted.
