# Seed command contract

`gs seed` imports the published Shopify category dataset v0.1.0 using public
Git and GraphQL, without a daemon or external Git/ORAS executable. Starter (266
categories) is the default; `--selection full` explicitly selects 64,292.

The reader consumes OCI artifacts or local archives whose bytes are the OCI
layers. The default archive and manifest digests are pinned to the reviewed
v0.1.0 release. `--archive` supplies those same bytes offline.
The OCI reader accepts `--package REGISTRY/REPOSITORY:TAG` or a SHA-256 digest
reference. Without a source override it selects
`ghcr.io/gitstore-dev/data:0.1.0-starter` (or `0.1.0-full`). Starter remains the
default. The reviewed v0.1.0 manifest/archive digests remain the default trust
anchors, including mirrors. An explicit digest reference is itself an operator
trust anchor. Other tagged artifacts require an explicit approved
`--expected-manifest-digest`; local archives use `--expected-archive-digest`.
Checksums establish integrity against that operator-supplied trust anchor; they
do not independently authenticate a publisher or verify signatures. Unknown
formats, capabilities, APIs and selections fail before writes.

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

Inputs: selected context/installation, namespace, repository and branch; explicit
`--author-name` and `--author-email`; `--state-dir` for execution; `--dry-run`,
`--resume`, `--batch-size` (default 100, max 500), and `--batch-bytes` (default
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

Dry-run acquires/verifies content, reads the target and reports exact digest,
counts, identity, conflicts and batch boundaries, with no remote writes or
receipt/worktree changes. Downloads and extraction use owned, bounded staging;
no scripts, hooks, media, LFS or executable package content are permitted.
