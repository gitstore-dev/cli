# GitStore CLI documentation

Use `gs` to work with a GitStore installation or run a local GitStore deployment.
<!-- release-docs:docs-intro:start -->
Install the matching alpha.12 CLI/daemon pair using
[Homebrew, APT, DNF or npm](installation.md), or follow
[building from source](contributing/building.md) for contributor builds.
Confirm the Homebrew formula version before installing; the tap can lag a new
release while its update is reviewed. Direct packages are pinned to alpha.12.
<!-- release-docs:docs-intro:end -->

| I want to… | Guide |
| --- | --- |
| Install the GitHub-hosted packages | [Installation and qualified hosts](installation.md) |
| Select a remote installation and supply credentials | [Configuration](configuration.md) |
| Inspect resources, submit GraphQL, clone or sync a repository | [Remote commands](remote-cli.md) |
| Observe typed future changes and resume a journal | [Typed watches](watch.md) |
| Import v0.1.0 demo taxonomy with resumable Git batches | [Seed demo categories](seed.md) |
| Start, inspect or stop a local deployment | [Local deployments](local-runtime.md) |
| Configure local selection, credentials or offline images | [Local runtime configuration](local-runtime-configuration.md) |
| Build, test or change the implementation | [Contributing](contributing/README.md) |

Remote commands work without `gitstored`. Local execution currently provides the
core API/Git/controller profile with a default in-memory catalogue or explicit
retained Scylla catalogue. Deployment logs and registered standalone migration
are available in matching binaries. Alpha.6 native core acceptance covers Ubuntu
24.04 and Fedora 44 on x86_64 and arm64; macOS supports remote/control commands.
The optional OIDC graph has separate development evidence; this release's host
qualification covers the core profile. Admin/Storefront remain gated.
