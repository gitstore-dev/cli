# OCI seed acquisition evidence

This source increment implements CLI #58 on top of merged seed PR #86, base
`f43304736e9d2a42535ac1008f157624c7ced95f`. It is not a published CLI release.
See the [command contract](../../contracts/seed.md) and [operator guide](../../seed.md).

## v2 default and v1 compatibility (#88)

The CLI now defaults to the v2 category starter reference
`ghcr.io/gitstore-dev/category:0.2.0-starter`; its reviewed OCI manifest digest is
`sha256:a7bc8853a68f616730422bc1b571046c3f7c589f5e358e60342c784a5569bc3d`.
The separately pinned archive digest is
`sha256:fe38f3b74f568421520e26d434f39023bef82946e09c93097fafdbb78371427a`.
Archive and manifest digests are different identities. These pins verify bytes
against reviewed trust anchors; they do not authenticate the publisher or
establish signature provenance. The v1 category reader and
v0.1.0 trust pins remain explicitly selectable with `--package` or `--archive`.
With no package/archive, `--selection starter|full` resolves the corresponding
v2 category default. Explicit v2 bundle selection is taken from its validated
envelope; for v1, `--selection full` continues to select the full dataset.

The focused CLI test passed with:

```sh
cargo test -p gs --test seed_cli
```

It verifies that the implicit default remains package-unset, that
`--selection full` is preserved for source resolution, explicit v1 package and
archive parsing. V2 `--dry-run` produces a partial local-only plan with explicit
unchecked target, identity, authorization, conflict and deployment status; it
makes no GitStore requests. The acquisition source tests resolve the
package-unset starter/full choices to distinct v2 references and pinned
identities. These checks do not make a digest authenticate its publisher or
prove that a deployed target supports the package.
The GitStore `v0.1.0-alpha.13` schema reference is source-level contract evidence
only; it does not prove live compatibility.

The bundle/source validation run downloaded all three published v0.2.0 archives
from the release and passed
`seed_images::published_v2_archives_verify_against_archive_not_manifest_digests`
and `seed_bundle::tests::published_v020_archives_validate`. The local `seed_`
unit-test suite passed 26 tests; four opt-in tests were ignored. The fixture
source commit was `99dc78758964952d3c1b5f8b5caa7ab34dc3a558`. This verifies
published artifact bytes and bundle validation, not live target compatibility
or RBAC authorization.

Category-only v2 packages with empty `requirements.groups` now use the v1
seed-owned Git workspace, target reads, bounded batches, durable receipt and
resume-prefix reconciliation. The path requires the operator-selected alpha.12
contract profile, checks GraphQL repository identity and branch/namespace
conflicts, relies on server authorization at each Git push, and observes
materialized categories before dependent batches proceed. It does not bind
GraphQL and Git identities, independently discover deployment capabilities or
perform permission review; admission and readiness remain unverified. The
controlled `seed::tests::v2_submission_resumes_after_lost_git_reply_without_duplicate_pushes`
test runs the complete submission workflow against loopback GraphQL and
libgit2-backed Git HTTP fixtures, loses the first push reply, resumes from the
receipt, observes both resources and verifies only the unaccepted batch is
pushed. This is simulated contract evidence, not a live GitStore deployment
test.

V2 Role/RoleBinding imports use the public GraphQL reads and create mutations.
They require exact operator acknowledgement for every declared Group and
report that trust as `operator-attested-not-server-verified`; the CLI does not
create Groups or claim server-verified membership. Before role creation, the
CLI records pre-existing bindings that refer to that Role. This is not atomic:
concurrent unresolved bindings can become effective, and the CLI reports the
caveat. Mutations are ordered by bundle dependencies, saved in a protected
per-resource receipt, read back publicly and resumed without blindly retrying
uncertain outcomes. A definite rejection is retried only after a successful
public read confirms absence; failed/forbidden reads and uncertain outcomes do
not permit retry. Matching observations reconcile without mutation, while
conflicting resources stop the import.
The controlled
`seed::tests::rbac_submission_resumes_lost_role_reply_without_duplicate_mutation`
test simulates a lost Role mutation response, reconciles it from a public read,
then submits the dependent RoleBinding exactly once. It also verifies pre-
existing binding reporting and the concurrency warning. This is simulated
contract evidence, not live target authorization or deployment support.
The resume error-state tests cover definite rejection followed by successful
retry, uncertain outcome with absent or matching public state, conflicting
state, and a forbidden read; GraphQL classification tests ensure mixed/partial
error responses are not treated as definite rejection.

The opt-in
`seed_images::future_data_v2_group_contract_bundle_is_consumable` test passed
against generated v0.2.0 fixture bytes (archive SHA-256
`1836d8903b4bbabff432c0050feb1c3db2378e084784871f2ab7c4b2357e2a4f`); this
validates bundle consumption only.

The actual GHCR OCI acquisition test also passed:

```sh
cargo test -p gs --lib --locked seed_source::tests::published_ghcr_selections_match_release_archives -- --ignored
```

It verified the three published v0.2.0 manifest/config/layer chains and
corresponding archive content, including the RBAC artifact. This is registry
and artifact verification only; it is not deployed-target compatibility or
authorization evidence.

The RBAC package is an explicit access-grant opt-in, not selected by the
category default. The public API does not authoritatively verify Group
existence, trusted-provider mapping or membership; this path relies only on the
operator's unverified attestation and actual per-request server authorization.
No live target mutation was tested, and no deployed-target support is claimed.

## Dependency decision

Use the maintained [ORAS Rust OCI client](https://oras.land/docs/client_libraries/rust/)
at exact Git commit `71c08729adeb88fbdda43966ece962d32b58fb8d`, versioned upstream
as 0.19.0. This is the repository's existing reviewed image-backend pin, not a
claim that 0.19.0 has been published to crates.io. The released 0.18.0 client was
evaluated: its internal HTTP client cannot be replaced to enforce response-body
bounds and token-service credential-origin restrictions. The pinned source has
the required custom-transport and streaming APIs. Cargo.lock, source archive
checksums, full license descriptors and Cargo source identities bind that pin.
Update it deliberately, with review, rather than following an upstream branch.

The OCI library owns references, registry negotiation/authentication and blob
streaming. The CLI supplies the existing reqwest/rustls/ring stack through a
bounded read-only transport. It permits GET/HEAD, a shared deadline, 32 HTTP
exchanges, one download at a time and three redirects per request. Metadata is
limited to 1 MiB and archives to 128 MiB. Blob redirects remove credentials on
origin changes, reject userinfo/fragments and prohibit HTTPS downgrade. Token
services must be the registry origin or an explicitly approved separate origin.
Both declared and chunked response bounds are checked. Library error bodies,
URLs and signed queries never become CLI diagnostics.

The daemon image backend is a separate native-TLS workspace; importing its image
worker would couple a remote command to runtime/image dependencies. This change
reuses its reviewed OCI pin and source identities, while retaining the CLI's TLS
stack and data-only validation. No daemon, API, controller-manager or Git-service
code/dependencies changed. No dataset, source archive or executable was committed.
No external ORAS, Git, Docker or Python executable is needed by the operator.

The existing target-filtered Rust source/notice collector passed with no unresolved
entries on darwin-arm64, darwin-x64, linux-arm64 and linux-x64. New source-bound
components number 36 on each macOS target and one on each Linux target, whose
inventories already covered the image backend. The collector conservatively
covers resolved normal/build dependencies; these counts are not linked-code size.
It verified registry archives against Cargo checksums and the Git archive against
every pinned Git blob. Existing native/toolchain inventories were preserved.
Same-version dependencies with different source identities are rejected, rather
than silently reusing one workspace's source/notice record for another.

On macOS arm64, Rust 1.96.0, unchanged stripped workspace release profile:

| Source | `gs` bytes |
| --- | ---: |
| Clean merged base | 5,672,800 |
| OCI reader candidate | 6,847,696 |
| Increase | 1,174,896 (20.7%) |

Candidate SHA-256:
`25033501fadb3a64a469fe861431cb840f203feac8597d3042f17c1f28b00f86`.
This is a development measurement, not a signed release or Linux size result.
The additional protocol/types/async support has an explicit CLI size cost;
service binaries remain unchanged and no external helper is bundled.

## Verification

The pinned Rust format, warning-free Clippy, workspace test/build suite passed:
190 tests passed and 21 opt-in tests were ignored. Nine new disposable-registry
scenarios cover anonymous/private Basic and Bearer access, bad credentials,
credential-origin isolation, unapproved token services, cross-origin redirect
credential removal, chunked metadata limits, deadlines, cache corruption/ownership/
links/quotas, interrupted downloads without completed cache publication, changed
tags, immutable resume, and equal archive/content identities. The production
component contains no GitStore write path.

Actual anonymous HTTPS pulls from `ghcr.io/gitstore-dev/data` passed for both
reviewed v0.1.0 artifacts: 266 starter and 64,292 full categories. Both manifest
and archive digests matched the existing release pins. The data repository's
three-category `seed-v1` conformance fixture also passed, including prerelease
dataset version `0.0.0-fixture`, archive digest
`787926d556c500ac2abc6da1c556ff44333802c90e53038c2e023d4b5d32350e`
and manifest digest
`cd73db1e947a3d78ad44f80e57dbf676badbf484f81ddbe8ce441d1d8acd8c4e`.
The fixture's canonical source commit is
`04df0a756d4ec7d2ad359ff9cc526ef26d3c018e`; generated archives remain outside Git.

```sh
cargo test --locked -p gs --lib seed_source
cargo test --locked -p gs --lib published_ghcr_selections_match_release_archives -- --ignored
# Generate via the data repository's tests/bundle_fixture.py into an owned path.
GITSTORE_SEED_V1_FIXTURE=/absolute/fixture/package \
  cargo test --locked -p gs --lib upstream_v1_fixture -- --ignored
```

The published-image runner passed the existing seven Git scenarios and thirty
command cases, plus two separate namespace starter imports. Default batching now
uses actual GHCR acquisition with an explicit cache, process interruption,
registry-offline resume and a zero-new-push rerun. Batches of ten retain the local
archive path. The actual command ran with no external Git on PATH. The runner
removed only its own disposable Compose stack/volumes. API, Git service and
controller images all retained source revision
`66d9b3c13eacbed1b8487b8c4d6b0173b4cbcad2`; their exact digests match the
[seed baseline](seed.md#verification).

```sh
cargo build --locked -p gs
GITSTORE_SEED_ARCHIVES=/absolute/release-assets scripts/test-integration.sh --seed
```

Controlled HTTP/Postman verification passed 48 actual CLI requests and the
collection assertions (local Postman 1.84.0; CI pins 1.75.0). The full packaging
suite passed 109 tests with 12 environment-dependent skips; all 88 release
fixtures passed, including the actual pinned Release Please engine. Cargo's
release-version markers remain present. Postman skill refresh still failed with
macOS keychain `SecItemCopyMatching -50`; checked-in guidance was used and no
cloud workspace content was published.

## Limits

Trust means reviewed default release pins or an explicit operator-approved
SHA-256 obtained through a trusted channel. This reader does not independently
authenticate arbitrary publishers or verify Sigstore signatures. Standalone
custom archives prove archive identity, not an unseen OCI manifest; cache hits
are not proof of current registry authorization. Private authentication was
tested with disposable loopback HTTP registries; public GHCR used actual HTTPS.
Private hosted-registry/provider qualification and native credential-store
integration are separate from these protected-file reader tests.

Successful acquisition implies neither Git submission nor terminal admission or
readiness. Those existing seed outcomes remain separate, with admission/readiness
unverified pending #59/upstream #501/design #603. Full archive verification is not
full-taxonomy live-ingestion performance qualification. No development-provider
replica or production availability claim is introduced.
