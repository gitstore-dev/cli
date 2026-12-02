# OCI seed acquisition evidence

This source increment implements CLI #58 on top of merged seed PR #86, base
`f43304736e9d2a42535ac1008f157624c7ced95f`. It is not a published CLI release.
See the [command contract](../../contracts/seed.md) and [operator guide](../../seed.md).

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
