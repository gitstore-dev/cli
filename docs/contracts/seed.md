# Seed command contract

`gs seed` imports the published Shopify category dataset v0.1.0 using public
Git and GraphQL, without a daemon or external Git/ORAS executable. Starter (266
categories) is the default; `--selection full` explicitly selects 64,292.

The initial reader uses the published GitHub Release archives, whose bytes are
identical to the OCI layers. The archive and manifest digests are pinned to the
reviewed v0.1.0 release. This is a fixed trusted-release policy, not verification
of arbitrary publisher signatures. `--archive` supplies the same bytes offline.
Arbitrary OCI references, private registries and future versions remain #58 work.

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
