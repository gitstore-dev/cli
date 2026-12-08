# CLI configuration

Start from [examples/config.toml](../examples/config.toml), replace the example endpoints
with public installation endpoints and save it under the OS user configuration directory:
`~/Library/Application Support/gitstore/config.toml` on macOS or
`${XDG_CONFIG_HOME:-$HOME/.config}/gitstore/config.toml` on Linux. Use `--config` or
`GITSTORE_CONFIG` for an explicit path. No context-create or login workflow is required.

Run `gs context list`, `gs context use development`, `gs context show` and
`gs config validate`. Flags override environment, then saved context, then defaults.
Empty values and ambiguous cross-installation selection fail. GraphQL and Git URLs
are configured independently, retaining proxy prefixes. HTTPS is required, except
explicit `allow_loopback_http = true` for a loopback development endpoint.

Selection changes use a locked atomic replacement and sync the saved file. Directory
sync is best effort only when the filesystem explicitly reports it unsupported. A
real directory-sync failure after replacement returns exit 1 (`CONFIG_DURABILITY`,
stage `persistence`) and states that the selection changed but crash durability is
unconfirmed; inspect `gs context show` before retrying.

Existing GraphQL credentials come from the OS store by default. Service is
`dev.gitstore.gs`; user key is compact JSON `[endpoint,issuer,account,"graphql"]`
with the normalized full GraphQL endpoint. Provision the entry using native OS
secret-store UI or your secret manager; never put secrets in shell arguments.
Linux uses the session Secret Service; macOS uses the user Keychain. An unavailable
store is an error, not an implicit plaintext fallback.

For per-invocation input use `--credential-stdin` or `--credential-file /protected/path`.
A file must be a regular non-symlink file owned by the user, mode 0600 or stricter,
containing a raw single-line token. Ordinary remote commands never persist this override. Stdin can
have only one consumer, so it cannot simultaneously supply credentials and a request.
`auth status` reports local presence only. `auth token` deliberately prints the token
and accepts no output option. `auth logout` deletes only the selected OS-store entry
and reports remote invalidation unsupported; caller-managed files are not deleted.

Git material has a separate key and audience. Its `git_auth` config selects Basic
(actual username/password) or Bearer. Optional `credential_file` is an explicit
protected-file source containing JSON username/password or token; otherwise the
OS store is used. A GraphQL token is never substituted as a Basic password.
See [the config contract](../specs/002-m1-remote-cli/contracts/config.md) for exact
identity fields. No daemon, browser login or Git executable is required.

For GitStore alpha.9, explicitly select
`contract_profile = "gitstore-alpha9-2026-11-05"` and configure the Admin endpoint
including `/admin/graphql`. The legacy `m0-2026-10-27` profile keeps its original
File selector. The alpha.9 profile supports File name or ID reads, non-Product
core resource JSON/YAML reads/lists and exact Namespace/Repository creation inputs.
File IDs need no namespace. There is no File write mapping. Product operations are
unsupported on M0 and alpha.9 server schemas. Use an alpha.12 context for current
Product operations; no separate Product profile is required. These client additions
have controlled validation; shipped-version acceptance is still open.

To also list Files and service accounts, select
`contract_profile = "gitstore-alpha12-2026-11-26"`. It accepts everything the alpha.9
profile does for non-Product operations, plus `gs list file` and
`gs list serviceaccount`; `gs list variant` and `gs read variant` remain available
from alpha.9. Product operations under this context use the current keyed schema
documented below. Typed watches require alpha.9 or the source-bound Product profile.
A command that needs an incompatible
profile fails with
`UNSUPPORTED_CAPABILITY` before any request.
Selecting the remote contract does not change local runtime image pins.

Product operations under the alpha.12 context use the current keyed option schema,
bound to GitStore source revision
[`4b3641c237bab2eb1f358e602d8b01eefd121d6c`](../runtime/profiles/product-keyed-4b3641c2-evidence.json);
this evidence is not a moving `latest` alias, release claim, or discovery mechanism.
No separate Product opt-in profile is required for create, read, list, delete or
writable Markdown export. Product options are `key` plus
`inline { title dataType values { key title } }` for these operations.
Product `categoryRef` remains its separate
existing resource reference. Create/delete responses return Product identity only;
use read/list for complete option values. No option-reference form or legacy string-value
conversion is supported. M0 and alpha.9 Product schemas are unsupported; no fallback
query or profile inference is attempted. Product watches still require the separate
source-bound Product profile because alpha.12 changed bookmark/resume semantics.
ProductVariant read/list fail before a request under that profile because the same
upstream revision changed its projection independently. See the
[recorded source evidence](../runtime/profiles/product-keyed-4b3641c2-evidence.json).

With the alpha.12 context, use `gs read product NAME --authoring -o markdown`
for a writable Markdown projection. Product/Category bodies preserve Unicode and line endings. Export
omits controller status and server metadata; resolved reference identity fields
are read-only. Unknown/unrepresentable author fields fail explicitly, including
nonempty Namespace/Repository body. Extended Namespace push-policy groups and
Repository pushPolicy are not accepted create inputs; a read containing those
groups cannot silently become a lossless authoring export. Plain Markdown
presentation without `--authoring` remains unsupported.

`gs api-resources` and `gs explain product.spec.title` use local built-in
contract knowledge and require no configuration, credentials, network or daemon.
Their `--profile` option accepts the recorded M0, alpha.9, alpha.12 and keyed-Product
profiles; the default alpha.12 view includes current Product option input/output
field details. Their output includes the source revision, profile, field types, writable
fields and implemented operations. Selected context configuration is not consulted.
Arbitrary CRDs, server discovery and author updates remain gated. Typed name/label
watches are available in this explicit profile; see [watch behavior](watch.md).

For the shipped static-user provider, configure the selected account explicitly:

```toml
[contexts.development.accounts.operator.auth]
version = 1
provider = "static-users"
username = "operator"
```

The context must also select a profile with the verified alpha.9 auth contract,
such as alpha.9 or alpha.12. This mode extends the GraphQL
credential identity with provider, version and username; it does not reuse an
unqualified legacy entry or Git/registry credential. The OS store remains the
default. An unavailable or locked store fails without prompting or fallback.
Session changes hold a private per-identity lock beneath
`${XDG_STATE_HOME:-$HOME/.local/state}/gitstore/auth`. Concurrent operations on
the same identity fail explicitly; unrelated accounts use separate locks. These
locks coordinate CLI processes and do not provide transactional remote rotation.

```sh
gs auth login --username operator --password-file /absolute/private/password
gs auth refresh
gs auth logout --remote
```

Login also accepts redirected `--password-stdin`. It never prompts or opens a
browser and accepts no password argument. Competing stdin consumers fail before
network writes. With these three explicit session commands,
`--credential-file /absolute/private/session` selects a protected atomic session
destination/source; login creates it, refresh replaces it, and confirmed remote
logout removes it. Its parent must be private and user-owned. This is an explicit
fallback, never an automatic one. Default local logout still removes only the OS
entry and does not invalidate the remote session or delete caller-managed files.

Refresh consumes the old session token. A lost response or persistence failure can
leave rotation uncertain; do not retry blindly. Review the error and log in again.
Remote logout removes local material only after server confirmation. Auth results
contain no issued tokens; only explicit `auth token` prints a secret. Arbitrary
OIDC/device flows and discovery remain unavailable.
