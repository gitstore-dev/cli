# Seed demo categories

This source increment adds `gs seed`; it is not in an already published CLI
release. It consumes the canonical [v0.1.0 data release](https://github.com/gitstore-dev/data/releases/tag/v0.1.0)
without a daemon or external Git/ORAS/Python executable. Data and executable
helpers are never embedded in the CLI or core services.

Use a provisioned, empty repository and a namespace containing no categories.
Configure the independent public GraphQL and Git endpoints and credentials as in
[configuration](configuration.md). The target must implement the explicitly
selected `gitstore-alpha12-2026-11-26` contract profile, including repository-scoped
namespace inference. Setting this profile is an operator assertion about that
deployment, not automatic server capability discovery or an upgrade.

Preview target identity, artifact digests, counts, conflicts and batch boundaries:

```sh
gs --context demo --namespace demo --repository catalog --ref main seed \
  --author-name 'Demo Operator' --author-email 'operator@example.com' \
  --dry-run -o json
```

**Starter is the default:** 266 categories across Gift Cards, Luggage & Bags and
Media. The default source is `ghcr.io/gitstore-dev/data:0.1.0-starter`, downloaded
on demand using a native Rust OCI client over HTTPS. Full selects `0.1.0-full`.
Both archive and OCI manifest digests are pinned to the reviewed v0.1.0 release;
catalogue credentials are never sent to the registry or redirects. The reader checks
the compressed identity before bounded decompression and validates safe canonical
tar headers, file checksums/inventory, identities, parent closure, navigation and
MIT notices. Category Markdown remains namespace-free and byte-for-byte unchanged.
It never executes package content. Digest equality does not independently
authenticate a publisher. Approve expected digests through a trusted release
channel; arbitrary artifacts are not trusted automatically. A floating `latest`
tag, where published, means starter; the CLI default remains versioned and pinned.

## Registry and offline acquisition

Select a registry mirror or explicit immutable OCI reference with `--package`:

```sh
gs --context demo --namespace demo --repository catalog --ref main seed \
  --package registry.example/demo/categories:0.1.0-starter \
  --author-name 'Demo Operator' --author-email 'operator@example.com' \
  --dry-run -o json
```

A mirrored tag defaults to the same reviewed v0.1.0 digest. For another approved
artifact, supply `--expected-manifest-digest sha256:<approved-digest>` or an explicit
`registry/repository@sha256:<approved-digest>` reference. Only the supported v1
category package format/APIs and selected starter/full identity are accepted.
The tag is resolved once and compared with that trust anchor. Resume fetches the
immutable digest, so moving a tag cannot change an interrupted import.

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

`--archive /absolute/selection.tar.gz` remains available for downloaded release
archives. Other approved local archives require `--expected-archive-digest`.
Content identity is the archive SHA-256. A standalone custom archive cannot prove
an OCI manifest identity, so that field is absent/null; use the verified OCI cache
to resume an OCI-based receipt offline. The reviewed v0.1.0 archive/manifest pairing
is known and remains interchangeable. No external ORAS/Git/Python is required.

Execute with an absolute state directory under an existing owned parent:

```sh
gs --context demo --namespace demo --repository catalog --ref main seed \
  --author-name 'Demo Operator' --author-email 'operator@example.com' \
  --state-dir "$HOME/demo-seed" -o json
```

The private directory (0700), receipt (0600) and exclusive local lock retain
planned Git commits, target/account/artifact/author binding and observed resource
UIDs, without credentials. Each separate fast-forward push adds at most 100
resources and 4 MiB by default. `--batch-size` accepts 1–500; `--batch-bytes`
accepts 1–8 MiB. Parents are observed in earlier pushes before their children are submitted.
MIT notices count toward the first batch. Git identity must be
explicit; ambient Git/CI identity is never adopted. Ordinary repository sync keeps
its no-commit/no-rewrite contract; only the seed-owned workspace creates commits.

After interruption, repeat **the same arguments** with `--resume`. Increasing
`--timeout` or supplying the same archive bytes at another local path is allowed.
The remote branch is reconciled with the saved plan under current authorization:
acceptance with a lost reply advances the prefix without blindly pushing again.
Foreign ref edits/rewinds, collisions, changed target/account/digest/author/batch
settings, unsafe receipts and changed resource UIDs stop the import. Keep the
state directory until you no longer need resume/revalidation evidence.

Full is explicit and may need a larger deadline or several resumptions:

```sh
gs --context demo --namespace full-demo --repository catalog --ref main \
  --timeout 30m seed --selection full \
  --author-name 'Demo Operator' --author-email 'operator@example.com' \
  --state-dir "$HOME/full-demo-seed" -o json
```

Full contains 64,292 categories and 26 roots. This is bounded functionality, not
full-taxonomy ingestion performance qualification or a development-provider HA
requirement. The command deadline defaults to five minutes. For offline acquisition,
add `--archive /absolute/v0.1.0-selection.tar.gz`; it must match the pinned digest.
Interrupted downloads restart in fresh bounded staging; persistent caching is opt-in.
No remote writes precede the durable plan. After acquisition failure, rerun the
initial command. If a partial state directory has files but no receipt, preserve
it and select a fresh empty directory. A completed receipt remains resumable.

## Interpret results

`SeedResult` uses the normal v2 JSON/YAML envelope or a human table; progress goes
to stderr. `submission: accepted` means Git accepted the planned ref updates.
`materialization: observed` means public categories match their expected source
revision, desired content and retained UID; this observation gates dependent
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
