# Shared CLI Behavior

**Status**: Accepted M0 client design, 2026-10-27; not implemented.

The [matrix](command-matrix.md) controls what can be offered. This document specifies
client behavior, never new server capabilities. EVD-003 identifies this design.

## Selection and transport

Resource CRUD/read/watch and direct GraphQL use the public installation endpoint;
repository clone/sync uses Git; lifecycle/migration uses the daemon. No fallback between
write paths, direct datastore access, server repository writes or internal gRPC calls.
Remote catalogue operations never initialize the local runtime.

Precedence is explicit flags, environment, selected context/configuration, defaults.
GitStore environment variables use the `GITSTORE_` prefix.
Accepted selector flags are `--context`, `--endpoint`, `--account`, `--namespace`,
`--repository`, `--ref` and `--deployment`; their environment equivalents are
`GITSTORE_CONTEXT`, `GITSTORE_ENDPOINT`, `GITSTORE_ACCOUNT`, `GITSTORE_NAMESPACE`,
`GITSTORE_REPOSITORY`, `GITSTORE_REF` and `GITSTORE_DEPLOYMENT`. Empty required values
and contradictory explicit identities fail
with exit 2. An endpoint override cannot reuse another installation's credentials;
require a matching account entry or protected explicit credential. Normalize trailing
slashes without discarding reverse-proxy base paths. Require HTTPS except an explicit
loopback development installation. Never discover by dropping path prefixes.

Context holds endpoint, account/provider, default namespace and optional repository/ref.
Runtime deployment selection is separate. `auth switch` and `context use` update the
same store atomically; switching account cannot silently cross installations. `context
show` and validation show effective non-secret values and their source. Missing context
or ambiguous accounts fail instead of selecting an arbitrary saved entry. Component
configuration validation must preserve its selected server version's layering rules.

`gs config validate` validates CLI configuration. `gs <component> config validate`
validates the named component using its own versioned schema and existing layering,
and reports effective non-secret settings, sources and actionable errors. This family
is not restricted to the controller. Unknown component names fail with exit 2; a known
component without an available validation contract fails unsupported with exit 6.

Namespace is cluster-scoped: select by name or exact Relay ID. Namespaced kinds use
namespace/name or their typed Relay ID; resolve names to exact identities before delete.
Reject an ID decoded as another kind. The user-facing `category` maps to manifest
`CategoryTaxonomy`. Deleting Namespace must explain dependency restrictions; ordinary
repositories/catalogue contents block deletion, not an automatic cascade. Deleting a
resource requests termination; final cleanup belongs to controllers.

`read` and `delete` accept `<kind> <name>` and `<kind>/<name>`, as `kubectl get kind/name`
does. `<kind>/<name>` is never `namespace/name`: the namespace comes from `--namespace`,
`GITSTORE_NAMESPACE` or the selected context. Combining `<kind>/<name>` with a separate
name or `--id`, an empty part or more than one slash is a usage error before any request.

## Authentication

Use advertised installation/provider/flow capabilities individually. Absence of shared
discovery is DEP-001; explicit documented legacy static-session mode may be selected
by configuration, with server compatibility verified before use. Never infer device,
refresh or revocation from “OIDC” or response field names. No embedded public-client
secret, IdP password emulation or automatic downgrade to a weaker identity.

Store credentials in the OS credential store under installation/issuer/account.
Protected input may be stdin or a permission-restricted explicit credential file;
do not encourage secret command-line arguments. File persistence fallback is opt-in
and user-only. Registry secrets use registry/account records, never catalogue accounts.
macOS Keychain authorization dialogs are allowed only when `--non-interactive` is not
in effect and stderr is a terminal; otherwise access fails without prompting. A denied
read of an existing item (for example one written by a different ad-hoc-signed build,
see [ADR 0003](../ADRs/0003-runtime-assets-packaging.md)) must report that cause and the recovery steps, not a generic error.
Persist rotated credentials atomically, preserving prior state on storage failure.
Device login obeys advertised intervals, slow-down, denial, cancellation and expiry.

`auth status` distinguishes local presence from server verification. Logout removes
local material and reports remote invalidation as completed, unsupported or failed;
local-only logout must say so. `auth token` is the only explicit credential-output
operation and never runs as part of status/diagnostics. Current local sessions may
return identical access/refresh values; the OIDC JWT validation provider cannot issue,
refresh or revoke issuer sessions (EVD-010).

## Input, output and automation

Resource create/update accepts UTF-8 Markdown with YAML frontmatter; require kind,
apiVersion and identity, validate supported fields and reject controller-owned status.
No implicit purge, owner/status mutation or placement hint. Preserve supported raw body;
reject nonempty Namespace/Repository body when the selected mutation cannot carry it.
Missing client-version preconditions block safe author updates (DEP-009); a read-before-
write check alone does not prevent a race. Do not substitute a controller-status API.

`-o`/`--output` accepts json/yaml/table/markdown only where applicable:

The next alpha changes standard successful JSON and YAML output to a
`cli.gitstore.dev/v2` envelope, ordered `apiVersion`, `kind`, `summary`, `data`.
Resource reads place the complete resource in `data.resource`; resource lists
retain `data.items` and `data.pageInfo`. Other commands place their result in
`data`. Scripts consuming the former top-level fields must migrate. Direct
GraphQL responses, watch NDJSON, authoring Markdown, and machine-readable stderr
diagnostics retain their existing shapes.
The result kinds are `ResourceRead`, `ResourceList`, `MutationResult`,
`ContextResult`, `ConfigResult`, `AuthResult`, `CatalogResult`,
`DeploymentResult`, and `OperationResult`. `summary` is a concise projection;
`data` remains the complete command result. YAML serialization rejects a number
that cannot be represented without changing its value rather than silently
rounding it.

| Commands | Default | Applicable formats |
| --- | --- | --- |
| Resource read | table | table/json/yaml; markdown when body is exposed, gated by DEP-005. |
| Resource list | table | table/json/yaml; no markdown list concatenation. |
| create/update/delete | table summary | table/json/yaml; no markdown. |
| context/auth status/validation, deployment inspect/list | table | table/json/yaml with redaction. |
| api-resources/explain | table | table/json/yaml using proven mappings only. |
| api graphql | json | json only, preserving GraphQL response shape. |
| watch and deployment logs | human stream | table denotes human lines; json denotes one event per line. |
| sync/start/stop/migrate | table summary | table/json/yaml, preserving identities and pending state. |
| auth token | raw token | Raw text only; reject output flags rather than leak via generic serializers. |
| help/version | text | Local text; no runtime download or server contact. |

Stdout contains only the requested result. Diagnostics/progress go to stderr. For
machine mode, stderr diagnostics are JSON objects with safe fields; raw GraphQL data
remains on stdout. Honor `NO_COLOR`; redirected output has no ANSI styling. Markdown
is rendered only on a TTY; redirection emits exact raw body. Unsupported formats fail
before side effects. Streaming JSON is NDJSON, not an unterminated JSON array.
Human tables use headers and aligned rows, retain Unicode, and escape terminal control
characters. Rows remain on one line, including on narrow terminals. Authentication
status reports local credential presence separately from server verification; it never
includes credential contents.

`--non-interactive` or `GITSTORE_NO_INPUT=1` never prompts or opens a browser. Missing
credentials, target selection or destructive-action choices fail before submission.
Explicit delete and stop with a named target are sufficient intent; scripts cannot
rely on interactive defaults. First-use runtime provisioning requires explicit
`--allow-provision` in non-interactive mode or existing verified offline/cache assets;
interactive first use describes downloads and obtains consent. This grants no privilege
elevation. Other commands and cache-only startup never fetch unrelated assets.

Bound multi-document input at 100 documents and 16 MiB total UTF-8 input by default;
reject excess before submission. Return document index/identity, submitted flag, precise
outcome and revision/operation when known for every attempted item; after a stopping
error, mark remaining items not submitted. No multi-resource transaction. Resume only
failed/unsubmitted items explicitly; never retry successful writes blindly.

## GraphQL request grammar

`-f key=value` supplies a literal UTF-8 string. `-F key=value` recognizes exact `true`,
`false`, `null` and decimal integers in ±(2^53−1); otherwise it is a string. Leading
`@path` reads a UTF-8 file as the value; `@-` reads stdin once. File contents are text,
not automatically parsed as JSON. Invalid/oversized input fails before transmission.
Ordinary keys are variable names; reserved `query` and `operationName` build the envelope.
Use each key once; no dotted/bracket nesting syntax. Arrays/objects and exact unusual
numeric values are provided using `--input <file|->`, a complete JSON envelope with
`query`, optional `operationName`, and `variables`. `--input` cannot be mixed with -f/-F.
Input limit is 16 MiB; query must be nonempty text, variables an object, operationName
text. Reject duplicate JSON keys and multiple stdin consumers.

Examples: `-f query='query($n: Int!) { ... }' -F n=3` makes numeric n; `-f n=3`
makes string n. `-F query=@query.graphql` reads a query. `-f query=@query.graphql`
is a literal string and is not treated as file input. A multi-operation document must
specify operationName. The client sends only the selected installation/credential.

Preserve the server's `data`, `errors` and `extensions`, including partial data. HTTP 200
with nonempty errors fails. Do not print a fabricated all-success result or discard
partial data. Mutations have no automatic retries without proven server idempotency.
Transient read retries are capped at two additional attempts within the caller deadline,
honor Retry-After when it fits, and never change credentials or transport.

## Repository cloning

`gs repository clone <repository> [directory] [--remote <name>]` resolves the explicit
repository in the selected installation and namespace, then clones through its public
Git endpoint using supported Git credentials. The destination defaults to the repository
name. The remote defaults to `gitstore`; `--remote origin` or another valid Git remote
name overrides it. Validate the remote name before cloning. Create only the chosen
remote, with no additional `origin` alias. When a branch is checked out, configure it
to track the corresponding branch on that remote. An empty repository has no branch
to check out or track yet. Reject a nonempty destination without overwriting contents.
Clone success means the local Git clone completed; it submits no admission or
reconciliation operation. Git progress goes to stderr.

## Repository synchronisation

Resolve from the current Git worktree even in a subdirectory. An explicit repository
overrides inference; `--remote` and `--ref` resolve remaining ambiguity. Validate remote
against the selected installation and resolve the full ref. Determine eligible remotes
from their URLs, regardless of name: `origin`, `gitstore`, and user-chosen names are
equally eligible when they resolve to the intended installation/repository. The name
`gitstore` alone neither establishes identity nor breaks ambiguity between eligible
remotes. Fail on no worktree/remote,
multiple eligible targets, mismatched installation or dirty worktree. No context fallback
that silently targets another repository.

For an untracked local branch and one eligible remote, infer the branch only when
the remote has no branches or its sole branch has the same name; otherwise require
`--ref`. A first push checks that the remote ref is still absent and does not alter
branch configuration. Fetch an existing selected remote ref into its remote-tracking ref. Do not modify the worktree
or local branch. If the remote is equal, report no new submission. If remote is an
ancestor of local, push a normal fast-forward update; if local is behind or histories
diverge, report conflict and require explicit user Git action. No commit, reset, rebase,
merge or force push. Concurrent remote advancement is a conflict, never force-retried.
No GraphQL write fallback. Use only supported Git credentials.

Git side-band progress is stderr and flushed as received. The reviewed server snapshot
buffers receive-pack responses, so end-to-end live progress is DEP-016; the CLI must not
claim streaming delivery until server/proxy validation. Closed Git responses are not a
resumable admission tail.

## Completion and errors

Track transport, admission and reconciliation independently. An accepted push exposes
the commit and admission/reconciliation as pending or unverified. GraphQL synchronous
admission still says nothing about controller readiness. `--wait=admitted|ready` requires
correlation to the submitted revision/resource generation (DEP-004), never an old Ready.
Unsupported waits fail before submission when known; timeouts preserve submission identity
and do not cancel detached work. ResourceVersion and watch cursor are distinct opaque values.

| Exit | Category | Examples |
| --- | --- | --- |
| 0 | completed or accepted submission | Pending states remain explicit; waits succeed only on requested condition. |
| 1 | unexpected failure | Client bug or uncategorized internal error. |
| 2 | invalid usage/configuration | Ambiguous selection, malformed input, dirty sync worktree. |
| 3 | authentication/authorization | Missing/revoked credential, denied scope. |
| 4 | missing target | Confirmed absent selected resource/deployment. |
| 5 | conflict | Stale precondition, divergent Git, dedupe key changed payload. |
| 6 | unsupported capability | Missing flow/mapping/wait/backend, incompatible protocol major. |
| 7 | deadline exceeded | Explicit wait/transport deadline, identity retained if known. |
| 8 | remote/runtime failure | GraphQL operation errors not classified above, admission/readiness failure, network/rate-limit exhaustion. |

Errors include `code`, `stage`, `retryable`, safe `message`, optional `operationId`,
`deploymentId` and `revision`. Never invent identity when submission is uncertain:
report `submission=unknown` and inspection guidance. For multi-document aggregate exit,
use the first nonzero outcome in input order; per-item errors remain authoritative.
Server codes are preserved; classify only codes with known semantics, not message guesses.

A missing target (exit 4) names the kind and name and the namespace it was looked up in,
and says whether that namespace came from `--namespace`, `GITSTORE_NAMESPACE` or the
selected context. Listing in a namespace the server does not know says the namespace is
missing. Lookups by ID do not blame the selected namespace. The server code stays `NOT_FOUND`.

A command run without the arguments it needs prints its help or usage to stderr, nothing to
stdout, and exits 2; the message lists argument names, never values. Under `-o json|yaml` it
keeps the structured diagnostic. Other parse errors stay generic because they can echo input.
A missing resource name lists the accepted spellings.

When a resource command fails, `-o json|yaml` still writes the raw GraphQL response to stdout,
and partial data is never dropped. The table view writes nothing to stdout when the response
has no data, so the diagnostic on stderr is the whole output; an error the CLI cannot explain
adds "use -o json for the server response". `api graphql` always keeps the raw response.

In the table view, `Ready` is the Ready condition's status with its reason when present.
Three states are distinct and none means Ready: `- (status not returned)` when the server sent
no status, `none reported (no conditions yet)` when the status has no conditions, and
`none reported (no Ready condition)` when conditions exist without a Ready one.

## Export fidelity

Hydrated JSON/YAML includes apiVersion/kind/metadata/spec/status and top-level body where
the server exposes them; omit absent fields rather than fabricate hydration. YAML uses
literal block scalars and correct chomping: `|-` for no final newline, `|` for one,
`|+` for multiple. Preserve Unicode, embedded blank lines and exact body newline count.
Do not fold Markdown. Structured output and authoring export remain distinct.

Authoring export emits writable frontmatter followed by raw body, strips status and
controller-owned metadata, and preserves identity and applicable supported author fields.
Its exact selection flag is withheld until DEP-005 conformance review. Re-import compares
semantics, not original formatting or key ordering. Datastore-only resources cannot be
exported as Git-ingress-compatible without an explicit mapping.

Page size is at most 100 or the smaller server bound. Never hydrate an entire catalogue
in memory. Preserve object versions and explain that independently paged results are
not an atomic snapshot without a server contract. Watch expiry requires an explicit
resnapshot; report the gap instead of claiming lossless continuation.

## Alpha.9 remote contract selection

An explicit `contract_profile = "gitstore-alpha9-2026-11-05"` selects the
source-verified alpha.9 remote subset. Configure its Admin GraphQL endpoint
(including `/admin/graphql`) independently from Git. File name reads use
`file(by: {namespacePath: {namespace, name}})` with a `FileBy!` variable; the
legacy `m0-2026-10-27` profile retains its flat File arguments. Alpha.9 ID reads
use `file(by: {id: RELAY_ID})` without requiring a namespace; mixed/empty selectors
fail before effects. File lists and writes remain unavailable. No error triggers a fallback
request to another endpoint or selector. Evidence: [alpha.9 source contracts](../../runtime/profiles/alpha9-evidence.json).
This does not upgrade the local runtime's alpha.8 image/schema pins.

Alpha.9 now selects full schema-verified metadata/spec/status/body projections
for supported non-Product core resource JSON/YAML reads and bounded lists.
Product operations are unsupported under this older schema profile. Tables remain concise.
`read --authoring -o markdown` emits only representable writable projections for
Namespace/Repository/Category; Product authoring uses the current keyed schema in
an alpha.12 context. It rejects unsupported kinds and nonempty scoped bodies. Controller status/server metadata and reference identity fields
are excluded explicitly. Unwritable extended spec groups are rejected, not
silently dropped. Namespace/Repository create accepts their exact public input
fields with `gitstore.dev/v1beta1`; Namespace omits namespace selection and
Repository requires a namespace. Neither input carries body or status. These are
controlled-tested client additions. Pinned alpha.9 memdb/static-users conformance
also passed; this does not qualify a binary release or an arbitrary provider.

Explicit version-1 static-user auth adds password-file/redirected-stdin login,
atomic refresh persistence and confirmed `logout --remote`; uncertain rotation is
not blindly retried. Local status/logout keep their narrower scope. See
[auth configuration](../configuration.md).

Typed alpha.9 name/label watches cover Namespace/Repository/Category/File,
with per-kind future-change bootstrap, bounded NDJSON and bound private durable
checkpoints. Expiry/gaps require explicit recovery; duplicates are possible.
ID watches remain DEP-018 and Collection remains DEP-002. See
[watch semantics](../watch.md); no snapshot or immediate existing-socket logout
revocation guarantee is implied.

## Alpha.12 remote contract selection

`contract_profile = "gitstore-alpha12-2026-11-26"` accepts the supported alpha.9
operations (reads, hydrated export, authoring, auth, projections), adds three list
capabilities, and uses the current keyed Product schema. M0 and alpha.9 Product
schemas remain unsupported.
Evidence: [alpha.12 source contracts](../../runtime/profiles/alpha12-evidence.json); the
three schema files are byte-identical in GitStore alpha.11 and alpha.12, and the generated
queries passed GraphQL validation against a running alpha.11 server.

| Command | Server field | Profile |
| --- | --- | --- |
| `gs list variant`, `gs read variant <name>` | `productVariants(namespace)`, `productVariant(by)` | alpha.9/alpha.12; not the source-bound Product profile |
| `gs list file` | `files(namespace)` | alpha.12 |
| `gs list serviceaccount` | `serviceAccounts` (cluster-scoped, no namespace) | alpha.12 |

`variant` is the user-facing name for upstream `ProductVariant`, as `category` is for
`CategoryTaxonomy`. Its projection is a core subset (title, sku, productRef, selectedOptions,
inventory, status conditions, body); pricing, media and resolved status are not projected.
`serviceaccount` is an Actor, not a catalogue resource: it has no spec, status or body, and
upstream has no single-read query, so `gs read serviceaccount` fails unsupported and points
to `gs list serviceaccount`. A capability newer than the selected profile fails unsupported
before any request. Mutations for `variant` and `file`, and any `serviceaccount` mutation,
are not implemented; delete, create and watch for these kinds fail unsupported. Typed watch
keeps requiring the alpha.9 profile because alpha.12 changed bookmark and resume semantics.
Upstream File list does not close DEP-007: upload, payload/LFS and credential readiness
remain open.

## Current Product schema

Product create/read/list/delete and authoring export in an alpha.12 context use the
current keyed schema, backed by
[the committed Product schema evidence](../../runtime/profiles/product-keyed-4b3641c2-evidence.json).
Create/read/list/delete and authoring export use the exact keyed option
projection: option `key`, `inline.title`, `inline.dataType`, and each value's
independent `key` and `title`. `categoryRef` remains its separate resource reference.
No legacy string-value conversion or alternate GraphQL write fallback is implemented.
No separate Product opt-in profile is required; M0 and alpha.9 Product schemas are
unsupported. Product create/delete mutation responses include identity only because
the source-bound API returns `context canceled` for nested Product option-value/status
fields; full option values are returned by read/list. The alpha.12 context retains
its broader list and seed capabilities. Product watch still requires the separate
source-bound Product profile because alpha.12 changed bookmark/resume semantics.
ProductVariant read/list remain available under alpha.12; the separate source-bound
Product profile rejects them because that revision changed their selection fields
independently.
