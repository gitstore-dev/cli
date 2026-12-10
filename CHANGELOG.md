# Changelog

## Unreleased

### Breaking changes

- Standard successful JSON and YAML output uses the `cli.gitstore.dev/v2`
  envelope. Scripts must read command results from `data`. Direct GraphQL,
  watch NDJSON, authoring Markdown, and stderr diagnostics retain their shapes.

### Fixes

- Sync a first local commit to an empty remote branch, detecting concurrent
  branch creation without forcing the update.

## [0.1.0-alpha.13](https://github.com/gitstore-dev/cli/compare/v0.1.0-alpha.12...v0.1.0-alpha.13) (2026-12-10)


### Features

* **cli:** use current Product schema by default ([d4898a2](https://github.com/gitstore-dev/cli/commit/d4898a2ff11f516ae08997f9167611b766a23610))
* render kubectl-style CLI tables ([2e33a73](https://github.com/gitstore-dev/cli/commit/2e33a7347d7d7f8f08819a86fcb9344e827dc75f))
* **seed:** add local v2 plan-only dry-run ([2f40399](https://github.com/gitstore-dev/cli/commit/2f403991bf07fb27485144433212e4000289fd80))
* **seed:** default to v2 and validate group identifiers ([0803181](https://github.com/gitstore-dev/cli/commit/08031818afbe222f930faaffabf1b67ef2bddeaf))
* **seed:** fetch verified OCI artifacts with bounded offline caching ([5089def](https://github.com/gitstore-dev/cli/commit/5089def0413ebbe4534cf236582b7fee31ec99d6))
* **seed:** import v0.1.0 datasets with resumable Git batches ([8cedf40](https://github.com/gitstore-dev/cli/commit/8cedf4028221de9e0b2202217a466eac6db403c1))
* **seed:** submit and resume v2 RBAC bundles ([877c483](https://github.com/gitstore-dev/cli/commit/877c48311c3b9c3f99b102c162ed175be9ba9d41))
* **seed:** submit v2 category bundles ([a0da7ed](https://github.com/gitstore-dev/cli/commit/a0da7ed4b43a2ea430fee727e3d90308f94c2fe9))


### Bug Fixes

* **ci:** poll integration service readiness ([f265bf9](https://github.com/gitstore-dev/cli/commit/f265bf9f625fa424d7b231d03c1a895ae3d1430a))
* **ci:** restore release markers and refresh guide audit ([cf257d5](https://github.com/gitstore-dev/cli/commit/cf257d513fb038bc11810e631e7524b4bf507eb3))
* **packaging:** refresh reviewed Ubuntu OpenSSL inputs ([f433047](https://github.com/gitstore-dev/cli/commit/f43304736e9d2a42535ac1008f157624c7ced95f))
* restore release markers and dependency notices ([fe72c40](https://github.com/gitstore-dev/cli/commit/fe72c4003c533c078b6ec0a604c3ae156cb4a38b))
* **seed:** make bundle staging linear ([cfae2a7](https://github.com/gitstore-dev/cli/commit/cfae2a7aba3b29eb748a285590d4dd6db0369978))
* **seed:** retry definite RBAC rejections safely ([6982314](https://github.com/gitstore-dev/cli/commit/698231470132de3e7b1b15cacd578e2e1fc1c1d4))
* **site:** refresh audited guide hashes ([9f8ce2e](https://github.com/gitstore-dev/cli/commit/9f8ce2e5877bad00603af229ef0e5163993af3cd))

## [0.1.0-alpha.12](https://github.com/gitstore-dev/cli/compare/v0.1.0-alpha.11...v0.1.0-alpha.12) (2026-11-26)


### Features

* **cli:** accept kind/name, explain missing targets and print help for incomplete commands ([49fc74c](https://github.com/gitstore-dev/cli/commit/49fc74ce7af7547225833419f2fb8949650702f3))
* **cli:** list variants, files and service accounts under the alpha.12 profile ([d419e16](https://github.com/gitstore-dev/cli/commit/d419e16fe59c48168339d2babbcfe73f89665abb))


### Bug Fixes

* **build:** retry pinned source downloads with backoff before the standard fetch ([21225ff](https://github.com/gitstore-dev/cli/commit/21225ff14516c2e66834bd202939db24397da091))
* **cli:** stop printing raw GraphQL errors to stdout in table output ([c7950b7](https://github.com/gitstore-dev/cli/commit/c7950b79765d8750dff7f86e47dff211d0cc75ac))

## [0.1.0-alpha.11](https://github.com/gitstore-dev/cli/compare/v0.1.0-alpha.10...v0.1.0-alpha.11) (2026-11-26)


### Bug Fixes

* **test:** unwrap CLI v2 envelopes in the release runtime fixture ([99029e6](https://github.com/gitstore-dev/cli/commit/99029e630d65f065eb5dee0d9c33ae412ffc9366))

## [0.1.0-alpha.10](https://github.com/gitstore-dev/cli/compare/v0.1.0-alpha.9...v0.1.0-alpha.10) (2026-11-25)


### Features

* **cli:** refresh output and support first-branch sync ([d6052c8](https://github.com/gitstore-dev/cli/commit/d6052c8e5c6606451bae01cdb62ff284a3816b98))


### Bug Fixes

* **build:** retry transient source download failures in release builds ([8c7e844](https://github.com/gitstore-dev/cli/commit/8c7e84427721bfe6f0ba18094ae66e345b9e49e8))
* **cli:** diagnose denied Keychain credentials and allow interactive approval ([e74d1fe](https://github.com/gitstore-dev/cli/commit/e74d1fe71f7d04a8815c152cd79d996ae5b925c3))
* preserve released website and support nonroot CI ([dd40d5c](https://github.com/gitstore-dev/cli/commit/dd40d5ca5ceca26ada0c562b919f19aa5d8945bc))
* repair output v2 CI and reduce redundant runs ([d1c10d0](https://github.com/gitstore-dev/cli/commit/d1c10d010b6b8aa646ddc3eb4bf80a1c342dfcca))

## [0.1.0-alpha.9](https://github.com/gitstore-dev/cli/compare/v0.1.0-alpha.8...v0.1.0-alpha.9) (2026-11-15)


### Features

* **docs:** fingerprint reviewed capability inputs across releases ([05ce7cb](https://github.com/gitstore-dev/cli/commit/05ce7cbce1ea8af9b06fe6ca7d29980d593aec48))
* **docs:** prepare and validate reviewed release proposals ([e7206ad](https://github.com/gitstore-dev/cli/commit/e7206ad2efe0b7343478436ef1128b0865914f60))
* **docs:** validate generated prose against reviewed capability baseline ([a003726](https://github.com/gitstore-dev/cli/commit/a0037261f497e7f66c255f0958c8e6e264dc7021))


### Bug Fixes

* bind documentation verification instructions to published bundle layout ([219d736](https://github.com/gitstore-dev/cli/commit/219d73686f1badc9678c83a008cce9ca25e88e35))
* **docs:** preserve stale proposals and isolate queue signals ([5eb01ce](https://github.com/gitstore-dev/cli/commit/5eb01cee24569ff6409763aa89ca65276037c837))

## [0.1.0-alpha.8](https://github.com/gitstore-dev/cli/compare/v0.1.0-alpha.7...v0.1.0-alpha.8) (2026-11-14)


### Bug Fixes

* queue verified formula after required checks without waiting on optional jobs ([e3fdad3](https://github.com/gitstore-dev/cli/commit/e3fdad392fb7804975d08135bc676a222f6090be))

## [0.1.0-alpha.7](https://github.com/gitstore-dev/cli/compare/v0.1.0-alpha.6...v0.1.0-alpha.7) (2026-11-14)


### Bug Fixes

* **footprint:** attribute only allocated output sections ([fd5a197](https://github.com/gitstore-dev/cli/commit/fd5a1972c7ecda214dd5b8928196bfd765564c35))
* **release:** preserve finalization evidence across incremental builds ([0fea793](https://github.com/gitstore-dev/cli/commit/0fea793bdbb127b49efba249532d83db317773b5))
* **release:** select signing subjects with pinned Python dependencies ([68bde1c](https://github.com/gitstore-dev/cli/commit/68bde1c65d8f3cd0c52c637b96d3c92df633da6a))


### Performance Improvements

* **daemon:** measure production footprint and stripping options ([8fc6c5e](https://github.com/gitstore-dev/cli/commit/8fc6c5e6c73498e217183fa457c4cfb01697dffa))
* **daemon:** record separate baseline package footprint ([08a3edf](https://github.com/gitstore-dev/cli/commit/08a3edf55712da834ab8a6e00bad49fca9cad385))

## [0.1.0-alpha.6](https://github.com/gitstore-dev/cli/compare/v0.1.0-alpha.5...v0.1.0-alpha.6) (2026-11-12)


### Bug Fixes

* **macos:** explain unavailable local runtime without XDG setup ([51b4cfb](https://github.com/gitstore-dev/cli/commit/51b4cfb48881dc42da5a91f5fe3da7650e4e12e9))

## [0.1.0-alpha.5](https://github.com/gitstore-dev/cli/compare/v0.1.0-alpha.4...v0.1.0-alpha.5) (2026-11-12)


### Bug Fixes

* **release:** propose Homebrew updates through protected branches ([8ed1aa1](https://github.com/gitstore-dev/cli/commit/8ed1aa1d5cc4772d69d57fde2e875adebe153af4))

## [0.1.0-alpha.4](https://github.com/gitstore-dev/cli/compare/v0.1.0-alpha.3...v0.1.0-alpha.4) (2026-11-10)


### Bug Fixes

* **ci:** run release automation on Node 24 ([4a6be76](https://github.com/gitstore-dev/cli/commit/4a6be7677f2d1a7dd15167571b6bdec3f89b67f2))

## [0.1.0-alpha.3](https://github.com/gitstore-dev/cli/compare/v0.1.0-alpha.2...v0.1.0-alpha.3) (2026-11-10)


### Bug Fixes

* enter fixture home only after switching users ([46ac874](https://github.com/gitstore-dev/cli/commit/46ac874ded4211b07dcbc325106f1d30a12d4a30))
* repair isolated Linux qualification fixtures ([9bb589a](https://github.com/gitstore-dev/cli/commit/9bb589afc90c0de15affae4e20a4a1eb03a39f9f))

## [0.1.0-alpha.2](https://github.com/gitstore-dev/cli/compare/v0.1.0-alpha.1...v0.1.0-alpha.2) (2026-11-10)


### Bug Fixes

* install declared Rust components before release builds ([45c22cf](https://github.com/gitstore-dev/cli/commit/45c22cf1ba5a08b58ef33a2b208b236fcbe2c8d4))

## [0.1.0-alpha.1](https://github.com/gitstore-dev/cli/compare/v0.1.0-alpha.0...v0.1.0-alpha.1) (2026-11-09)


### Features

* implement alpha.9 capabilities and prepare alpha releases ([abc36a2](https://github.com/gitstore-dev/cli/commit/abc36a2c39103185c53adf2a6b47e92ae907b2ca))
* prepare isolated hosted qualification for all release package channels ([507c5de](https://github.com/gitstore-dev/cli/commit/507c5de9a672f185a3f38803bbcd6cfd534fcf09))


### Bug Fixes

* create image cache downloads with private permissions ([2ccb848](https://github.com/gitstore-dev/cli/commit/2ccb8488a9fee763609c044d73a96753072e262d))
* detect formula trust capability in shallow Homebrew sources ([ce5a81d](https://github.com/gitstore-dev/cli/commit/ce5a81d66cb463a87e3c6d873091a184cbdd3252))
* embed image compression libraries in clean native builds ([1abf647](https://github.com/gitstore-dev/cli/commit/1abf6477945ca00dea2158d70f5b11c4ac6c3703))
* pin private unpacked image roots before execution binding ([108765e](https://github.com/gitstore-dev/cli/commit/108765eeb11f0d3b89ca44cf2d9e29953cf25be1))
* preserve idle watches and hash-lock privileged release dependencies ([2435ddf](https://github.com/gitstore-dev/cli/commit/2435ddf719729a06a6cf7749c7ff4d08b498e683))
* preserve packaging interpreter in complete candidate checks ([b438870](https://github.com/gitstore-dev/cli/commit/b438870146f7bd6cabc6fa7331b95f3fd027003a))
* require the configured publication approval gate before promotion ([6cf2f13](https://github.com/gitstore-dev/cli/commit/6cf2f13f9226f4ccca92335d8431f2ced148b16d))
* retry transient native source download failures ([0be7fee](https://github.com/gitstore-dev/cli/commit/0be7fee1d978e51bf353c27369fb03794fbb1e19))
* retry transient pinned libslirp source fetches ([4c37f94](https://github.com/gitstore-dev/cli/commit/4c37f943e5462706c086be7625e24108ae64a4d7))
* stage system review packages across fixture ownership boundaries ([20c2846](https://github.com/gitstore-dev/cli/commit/20c2846e79089214fb1576a5c16afc02f558d116))
* use an exact supported attestation identity and await Fedora boot ([730a3da](https://github.com/gitstore-dev/cli/commit/730a3da13ff07fe97c8407444a5722748410e5e8))

## Changelog

GitStore and this CLI are early-alpha software. Upstream schemas will continue
changing incompatibly. Upgrade compatibility, data preservation and recovery are
not guaranteed. Use, upgrade, migration or removal may cause data loss. Keep
independent backups and do not use prereleases for irreplaceable data.

No binary release has been qualified or published. Release Please will add
versioned entries from reviewed changes; this file is not publication evidence.
