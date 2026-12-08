# Work with a remote GitStore

[Configure your installation and credentials](configuration.md), then run `gs`
against its public GraphQL and Git endpoints. A local daemon, runtime download,
browser login and separately installed Git executable are not required.

For canonical demo categories, see [resumable seeding](seed.md). Starter is the
default and full is explicit. Seeding owns its import commits and workspace;
ordinary repository sync retains its no-commit/no-rewrite contract.

## Inspect resources

```sh
gs context show -o json
gs list repository --first 25
gs read product summer-shirt -o json
gs read repository/docs
```

Read/list are available for Namespace, Repository, CategoryTaxonomy
(`category`) and Collection. In an alpha.12 context, Product operations use the
current source-bound keyed option schema; no extra profile is required. M0 and
alpha.9 Product schemas fail explicitly.
With the explicit alpha.9 profile, File metadata can be read by namespace/name or
ID (`gs read file --id ID`, no namespace required), and ProductVariant is available as `variant` (`gs list variant`,
`gs read variant NAME`). With the explicit alpha.12 profile
(`gitstore-alpha12-2026-11-26`), `gs list file` and `gs list serviceaccount` also
work. A service account is cluster-scoped and list-only: the server has no
single-service-account read, so `gs read serviceaccount` is unsupported. Create,
update and delete for `variant`, `file` and `serviceaccount` are not implemented.
The source-bound Product evidence uses the current keyed option schema while the
alpha.12 context retains File/ServiceAccount list and other non-Product capabilities.
Product watch and ProductVariant read/list remain deliberately gated under the
separate source-bound Product profile because that revision changes journal and
Variant projections; alpha.9 and alpha.12 keep their existing behavior.
Product create/delete responses contain identity only; full option values are
available from Product read/list.

Select a resource as `gs read repository docs` or `gs read repository/docs`, like
`kubectl get kind/name`. The slash form is kind and name, never `namespace/name`:
the namespace comes from `--namespace`, `GITSTORE_NAMESPACE` or the selected
context. A missing resource names the kind, name and namespace, and says where the
namespace was selected, so a wrong context namespace is easy to spot. A command run
without the arguments it needs prints its help and exits 2.

List returns one page of 1–100 objects with an opaque continuation cursor. Use
JSON for structured resource inspection. Table is the default. The alpha.9 profile
supports full schema-exposed core JSON/YAML and conditional writable Markdown:
`gs read product summer-shirt --authoring -o markdown`. Unrepresentable authoring
fields fail explicitly; see [configuration and fidelity limits](configuration.md).
Legacy resource YAML and plain Markdown presentation remain unavailable.

In the table view, `Ready` shows the Ready condition's status and reason. A resource
with no status, no conditions yet, or conditions without a Ready one is labelled
as such, not as ready. When a command fails, `-o json` still writes the raw GraphQL
response to stdout; the table view prints only the diagnostic.

## Supply credentials for one command

If credentials are not in your configured OS secret store:

```sh
gs --credential-file /protected/token read product summer-shirt -o json
```

The file must be owned, regular, non-symlink and mode 0600 or stricter, containing
a raw single-line token. This override is not saved. See
[configuration](configuration.md) for stdin, OS-store and separate Git credentials.

## Submit GraphQL

```sh
gs --credential-file /protected/token api graphql -F query=@query.graphql
```

`-f key=value` supplies a string; `-F` recognizes booleans, null, safe integers and
`@file` text. Use `--input` for a complete JSON request envelope. Direct GraphQL
outputs JSON and preserves `data`, `errors` and `extensions`. HTTP 200 with GraphQL
errors still exits nonzero. Subscriptions are not available.

## Create and delete resources

Product and CategoryTaxonomy creation accept Markdown documents:

```sh
gs --credential-file /protected/token create -f product.md -f category.md
```

The CLI validates the whole batch first, preserves document bodies and submits in
order. If a submission fails, later documents remain unsubmitted; inspect the
reported per-document outcomes before retrying. Batches accept at most 100 documents
and 16 MiB total input.

Namespace, Repository, Product and CategoryTaxonomy deletion resolve the selected
resource before requesting deletion. A successful deletion request starts
termination; it does not prove that controller cleanup has finished.

With the explicit alpha.9 profile, `gs create -f namespace.md -f repository.md`
also accepts Namespace and Repository documents. Namespace is cluster scoped;
Repository requires a namespace. Both reject nonempty document bodies and
unsupported author fields before submission; see the
[profile and authoring limits](configuration.md). Legacy-profile scoped creation,
safe updates and Collection mutations remain unavailable.

## Clone and sync repositories

```sh
gs repository clone catalog
# Or choose the saved remote name:
gs repository clone catalog --remote origin
```

Clone defaults to a remote named `gitstore` and tracks the checked-out branch when
one exists. The destination defaults to the repository name.

Make commits using your Git-compatible editor/client, then submit them:

```sh
gs repository sync --remote gitstore --ref main
```

Sync requires a clean worktree, an existing remote branch and fast-forward history.
It does not commit, merge, rebase, reset or force-push. A remote name alone does not
identify the installation: selection uses the configured public URLs. Ambiguous
targets need an explicit repository or remote.

Git credentials are separate from GraphQL credentials. Configure the supported
Basic username/password or Bearer mechanism in [configuration](configuration.md).
The CLI does not use external credential helpers, filters or inherited auth/TLS
settings; TLS verification stays enabled.

## Outcomes and limits

Progress and diagnostics use stderr; requested results use stdout. Local selection,
auth and Git summaries also support YAML. `auth token` deliberately prints a raw
token and accepts no output-format option.

Remote requests default to a 30-second deadline; use `--timeout 5s` to change it.
Transient reads retry at most twice within that deadline. Mutations and pushes are
not blindly retried. A lost response retains known identity and reports uncertain
submission. Accepted transport does not prove server admission or readiness.

The explicit alpha.9 profile supports configured static-user login, refresh and
`auth logout --remote`, exact Namespace/Repository creation, hydrated JSON/YAML,
conditional authoring exports and [five typed name/label watches](watch.md).
See [auth configuration](configuration.md) for protected password input and
rotation uncertainty. `auth status` reports local presence. Default local logout
does not invalidate a remote session. Browser/device/OIDC discovery, safe author
updates, correlated remote waits, Collection watch/mutations, File upload/list,
arbitrary CRDs and catalogue publication remain unavailable.
