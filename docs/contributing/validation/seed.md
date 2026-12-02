# Seed implementation evidence

This source increment is based on CLI `fe72c4003c533c078b6ec0a604c3ae156cb4a38b`.
It adds the [seed contract](../../contracts/seed.md), not a published CLI release
or completion of all reader/admission work in issues #58 and #59.

## Dependencies and footprint

The fixed v0.1.0 reader uses existing reqwest/rustls HTTPS and git2 transport.
It downloads the official GitHub Release archive, identical to the published OCI
layer, and pins its reviewed SHA-256. A generic OCI client, private registry
credentials and arbitrary publisher trust remain #58 work. This avoids adding an
ORAS executable or implementing an ad hoc Distribution API client for a fixed
release. Operators need no Git, ORAS, Python, daemon or dataset embedded in `gs`.

SHA-256 reuses `ring` from the existing TLS dependency tree. Five new pure Rust
compression packages are locked: flate2 1.1.11, miniz_oxide 0.9.1, adler2 2.0.1,
simd-adler32 0.3.10 and crc32fast 1.5.6. Source checksums and complete upstream
license-file descriptors were added to all four release input inventories;
existing runtime dependencies remain present. The focused source-bound notice
tests passed (three tests); the full packaging suite ran 108 tests successfully
with 12 environment-dependent skips. No crate archives, datasets or executable files were
added to the repository.

On macOS arm64 with Rust 1.96.0 and the unchanged workspace release profile,
`cargo build --release --locked -p gs` produced:

| Source | Bytes |
| --- | ---: |
| Clean base `fe72c4003c533c078b6ec0a604c3ae156cb4a38b` | 5,457,168 |
| Seed implementation | 5,672,800 |
| Increase | 215,632 (3.95%) |

The seed development executable SHA-256 is
`e0aeaf21cc6562b2d9bb431e9b45709161d6abfe656161a49b32b23b8bbde1d8`.
This measurement is not a signed release, Linux size result or host qualification.

## Verification

The required format, warning-free Clippy, workspace tests (181 passed, 20 opt-in
tests ignored) and workspace build passed with the pinned Rust toolchain.
Controlled HTTP simulation also passed
with the actual `gs` executable; local Postman CLI was 1.84.0, whereas CI pins
1.75.0. No cloud collection was published. Refreshing checked-in Postman skills
failed with macOS keychain `SecItemCopyMatching -50`; the checked-in API guidance
and public source contracts were used.

Focused tests cover bounded/unsafe package handling, immutable archive snapshots,
duplicate keys, exact inventory, parent closure, private state and locks,
deterministic commits, explicit identities, unsupported waits, changed UIDs,
unknown state files, ref leases, accepted pushes with lost replies and reconciliation.
Seed reads retry throttling under the shared deadline; mutation retries remain
disabled and normal commands retain their existing retry policy.

Actual v0.1.0 starter and full archives passed native verification: 266 and
64,292 categories respectively. Native anonymous online starter acquisition also
passed. Both release archives passed `gh attestation verify` against the data
repository's release workflow and source commit
`a26e97b4e1ee3ffc0cf87723057c2dc4fb7a1f78`.

To repeat the opt-in archive tests, download the official release assets into an
owned directory, then run:

```sh
GITSTORE_SEED_ARCHIVES=/absolute/release-assets \
  cargo test -p gs --lib published_v010_starter_and_full_are_compatible -- --ignored
cargo test -p gs --lib published_online_starter_is_pinned -- --ignored
```

Published-image compatibility passed the existing seven Git scenarios and thirty
command cases, plus two independent namespace/repository starter imports. One
used shipping batch defaults, the other `--batch-size 10`. Each checked dry-run,
process interruption after submission, resumed completion and an exact rerun
with zero new pushes, with no external Git on the command's PATH. The runner
removed its own disposable Compose stack and volumes afterward.

```sh
cargo build --locked -p gs
GITSTORE_SEED_ARCHIVES=/absolute/release-assets \
  scripts/test-integration.sh --seed
```

All three published images had source revision
`66d9b3c13eacbed1b8487b8c4d6b0173b4cbcad2`:

| Image | Resolved digest |
| --- | --- |
| `ghcr.io/gitstore-dev/api` | `sha256:6625096e949e1d5e6807ef95c1697214b0a61aadd081bc15c415c0423e175aa6` |
| `ghcr.io/gitstore-dev/git-service` | `sha256:b0d832fb414021922edb4e798caf535c57b4fc01b5be1753d84227a80781b99f` |
| `ghcr.io/gitstore-dev/controller-manager` | `sha256:76ebce58713589aa2e57d33a1b4a1e7bcc43ef149175332673735332485f9317` |

At that revision public resource revisions are `branch@sha1:<commit>`
(`gitstore-api/internal/cataloggrpc/committed_manifest.go`). API defaults allow
20 roots/30 aliases (`gitstore-api/internal/config/endpoints.go`); seed uses at
most ten aliases. Parents are materialized from earlier pushes before submitting
children, independent of server file visitation order. Namespace-free package
bytes are preserved by raw blob creation, and observations verify the effective
namespace, title, body, parent, revision and retained UID.

## Limits

Git submission and public materialization were observed; terminal admission and
controller readiness remain explicitly unverified. Admission/ready waits fail
before I/O pending upstream #501/design #603. No human progress text is parsed as
durable evidence. Full archive validation is not full-taxonomy live ingestion
performance qualification. These disposable development-provider checks impose
no replica-safety requirement or production HA claim. Native keychain credential
coverage and cross-platform release qualification remain separate gates.
