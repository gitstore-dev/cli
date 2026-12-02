//! Read-only OCI acquisition. Registry protocol/authentication belong to oci-client;
//! this module owns trust anchors, transport policy, bounds and cache publication.
use crate::{
    cli::SeedArgs,
    error::{Error, Result},
    input,
    seed_bundle::{self as bundle, Package, check, deadline},
};
use futures_util::{StreamExt, TryStreamExt};
use http_body_util::{Limited, StreamBody};
use oci_client::{
    Client, Reference,
    client::{ClientConfig, ClientProtocol},
    secrets::RegistryAuth,
    transport,
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use url::Url;

const MANIFEST: &str = "application/vnd.oci.image.manifest.v1+json";
const ARTIFACT: &str = "application/vnd.gitstore.seed.v1";
const LAYER: &str = "application/vnd.gitstore.seed.v1.tar+gzip";
const EMPTY: &str = "sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a";
const MAX_METADATA: usize = 1024 * 1024;
const MAX_ARCHIVE: u64 = 128 * 1024 * 1024;
const MAX_CACHE: u64 = 256 * 1024 * 1024;

fn io<T>(r: std::io::Result<T>) -> Result<T> {
    r.map_err(|_| Error::usage("Cannot access private seed acquisition files"))
}
fn registry_error() -> Error {
    Error::remote(
        "OCI request failed; check registry access, credentials, trust digest and deadline (secrets withheld)",
    )
}
fn failed(end: Instant) -> Error {
    if Instant::now() >= end {
        Error::deadline()
    } else {
        registry_error()
    }
}
fn oci_error(error: oci_client::errors::OciDistributionError, end: Instant) -> Error {
    use oci_client::errors::OciDistributionError as E;
    if Instant::now() >= end {
        return Error::deadline();
    }
    match error {
        E::UnauthorizedError { .. }
        | E::AuthenticationFailure(_)
        | E::ServerError {
            code: 401 | 403, ..
        } => Error::auth("Registry denied the selected registry credentials or pull permission"),
        E::ImageManifestNotFoundError(_) => {
            Error::new(4, "NOT_FOUND", "Selected OCI manifest was not found")
        }
        _ => registry_error(),
    }
}
fn digest(value: &str) -> Result<&str> {
    value
        .strip_prefix("sha256:")
        .filter(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        })
        .ok_or_else(|| {
            Error::usage("Expected sha256: followed by 64 lowercase hexadecimal characters")
        })
}
fn loopback(url: &Url) -> bool {
    matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"))
}
fn safe_url(url: &Url, http: bool) -> bool {
    url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && (url.scheme() == "https" || (http && url.scheme() == "http" && loopback(url)))
}
fn origin(text: &str, http: bool) -> Result<Url> {
    let url = Url::parse(text)
        .map_err(|_| Error::usage("Registry authentication requires a valid URL origin"))?;
    check(
        safe_url(&url, http) && url.path() == "/" && url.query().is_none(),
        "unsafe registry URL origin",
    )?;
    Ok(url)
}
#[derive(Clone)]
struct Policy {
    registry: Url,
    token: Option<Url>,
    http: bool,
    end: Instant,
    requests: Arc<AtomicUsize>,
}
impl Policy {
    fn initial(&self, url: &Url) -> bool {
        safe_url(url, self.http)
            && (url.origin() == self.registry.origin()
                || self
                    .token
                    .as_ref()
                    .is_some_and(|o| o.origin() == url.origin()))
    }
    async fn send(
        &self,
        client: reqwest::Client,
        request: transport::Request,
    ) -> std::result::Result<transport::Response, transport::BoxError> {
        let deny = || -> transport::BoxError {
            std::io::Error::other("registry transport policy or bound rejected request").into()
        };
        let mut url = Url::parse(&request.uri().to_string()).map_err(|_| deny())?;
        if !self.initial(&url) || !matches!(request.method().as_str(), "GET" | "HEAD") {
            return Err(deny());
        }
        let method = request.method().clone();
        let mut headers = request.headers().clone();
        // Token-service calls always carry scope query parameters; a malicious
        // challenge cannot borrow a blob path to bypass the metadata bound.
        let blob = url.origin() == self.registry.origin()
            && url.query().is_none()
            && url
                .path()
                .rsplit_once("/blobs/")
                .is_some_and(|(_, d)| digest(d).is_ok());
        let limit = if blob {
            MAX_ARCHIVE as usize
        } else {
            MAX_METADATA
        };
        for redirect in 0..=3 {
            if Instant::now() >= self.end || self.requests.fetch_add(1, Ordering::Relaxed) >= 32 {
                return Err(deny());
            }
            let response = client
                .request(method.clone(), url.clone())
                .headers(headers.clone())
                .timeout(self.end.saturating_duration_since(Instant::now()))
                .send()
                .await?;
            if response.status().is_redirection() {
                if redirect == 3 {
                    return Err(deny());
                }
                let next = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| url.join(v).ok())
                    .ok_or_else(deny)?;
                // Only blob downloads can leave an explicitly approved origin.
                if !safe_url(&next, self.http)
                    || (url.scheme() == "https" && next.scheme() != "https")
                    || (!blob && !self.initial(&next))
                {
                    return Err(deny());
                }
                if next.origin() != url.origin() {
                    headers.remove(reqwest::header::AUTHORIZATION);
                }
                url = next;
                continue;
            }
            if response.content_length().is_some_and(|n| n > limit as u64) {
                return Err(deny());
            }
            let status = response.status();
            let response_headers = response.headers().clone();
            let stream = response.bytes_stream().map_ok(http_body::Frame::data);
            let body = transport::Body::wrap(Limited::new(StreamBody::new(stream), limit));
            let mut out = transport::Response::new(body);
            *out.status_mut() = status;
            *out.headers_mut() = response_headers;
            return Ok(out);
        }
        Err(deny())
    }
    fn client(&self) -> Result<Client> {
        crate::initialize_http_tls();
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .build()
            .map_err(|_| registry_error())?;
        let policy = self.clone();
        let service = tower::service_fn(move |request| {
            let p = policy.clone();
            let h = http.clone();
            async move { p.send(h, request).await }
        });
        let config = ClientConfig {
            protocol: if self.registry.scheme() == "http" {
                ClientProtocol::Http
            } else {
                ClientProtocol::Https
            },
            platform_resolver: None,
            max_concurrent_download: 1,
            ..Default::default()
        };
        Ok(Client::new_with_transport(config, service))
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credentials {
    registry: String,
    account: String,
    username: Option<String>,
    password: Option<String>,
    token: Option<String>,
}
fn authentication(path: Option<&Path>, registry: &Url) -> Result<RegistryAuth> {
    let Some(path) = path else {
        return Ok(RegistryAuth::Anonymous);
    };
    let text = zeroize::Zeroizing::new(input::protected(path)?);
    check(
        text.len() <= 16 * 1024,
        "registry credential input exceeds 16 KiB",
    )?;
    let c: Credentials = serde_json::from_value(input::json(&text)?)
        .map_err(|_| Error::usage("Invalid protected registry credential input"))?;
    let selected = origin(&c.registry, registry.scheme() == "http")?;
    check(
        selected.origin() == registry.origin()
            && !c.account.trim().is_empty()
            && c.account.len() <= 128,
        "registry credential origin/account differs",
    )?;
    match (c.username, c.password, c.token) {
        (Some(u), Some(p), None) if !u.is_empty() && !p.is_empty() => Ok(RegistryAuth::Basic(u, p)),
        (None, None, Some(t)) if !t.is_empty() && !t.contains(['\n', '\r']) => {
            Ok(RegistryAuth::Bearer(t))
        }
        _ => Err(Error::usage(
            "Supply either registry username/password or token",
        )),
    }
}
struct Cache {
    directory: PathBuf,
    _lock: File,
}
impl Cache {
    fn open(path: &Path) -> Result<Self> {
        check(path.is_absolute(), "cache directory must be absolute")?;
        let parent = io(path
            .parent()
            .ok_or_else(|| Error::usage("Invalid cache path"))?
            .canonicalize())?;
        let directory = parent.join(
            path.file_name()
                .ok_or_else(|| Error::usage("Invalid cache path"))?,
        );
        let lock = crate::seed::lock(&directory)?;
        let cache = Self {
            directory,
            _lock: lock,
        };
        cache.inventory()?;
        Ok(cache)
    }
    fn inventory(&self) -> Result<(usize, u64)> {
        let mut count = 0;
        let mut total = 0;
        for entry in io(fs::read_dir(&self.directory))? {
            let entry = io(entry)?;
            let name = entry.file_name();
            let name = name.to_str().ok_or_else(|| {
                Error::usage("Unknown seed cache file; preserve it and select a fresh directory")
            })?;
            if name == "lock" {
                continue;
            }
            let hex = name
                .strip_suffix(".json")
                .or_else(|| name.strip_suffix(".tar.gz"))
                .ok_or_else(|| {
                    Error::usage(
                        "Unknown seed cache file; preserve it and select a fresh directory",
                    )
                })?;
            digest(&format!("sha256:{hex}"))?;
            let meta = io(fs::symlink_metadata(entry.path()))?;
            check(
                meta.is_file()
                    && !meta.file_type().is_symlink()
                    && meta.nlink() == 1
                    && meta.uid() == unsafe { libc::geteuid() }
                    && meta.mode() & 0o777 == 0o600,
                "unsafe cache entry",
            )?;
            check(
                meta.len()
                    <= if name.ends_with(".json") {
                        MAX_METADATA as u64
                    } else {
                        MAX_ARCHIVE
                    },
                "cache entry exceeds bound",
            )?;
            count += 1;
            total += meta.len();
        }
        check(
            count <= 8 && total <= MAX_CACHE,
            "seed cache exhausted; select a fresh cache directory",
        )?;
        Ok((count, total))
    }
    fn path(&self, identity: &str, extension: &str) -> Result<PathBuf> {
        Ok(self
            .directory
            .join(format!("{}.{extension}", digest(identity)?)))
    }
    fn put(&self, identity: &str, extension: &str, source: &Path) -> Result<()> {
        let target = self.path(identity, extension)?;
        if target.exists() {
            return Ok(());
        }
        let (count, total) = self.inventory()?;
        let size = io(fs::metadata(source))?.len();
        check(
            count < 8 && total + size <= MAX_CACHE,
            "seed cache exhausted; select a fresh cache directory",
        )?;
        let mut file = io(tempfile::NamedTempFile::new_in(&self.directory))?;
        io(std::io::copy(
            &mut io(File::open(source))?,
            file.as_file_mut(),
        ))?;
        io(file.as_file().sync_all())?;
        file.persist_noclobber(target)
            .map_err(|_| Error::usage("Cannot publish seed cache entry"))?;
        io(io(File::open(&self.directory))?.sync_all())
    }
}
struct Envelope {
    layer: String,
    bytes: u64,
    version: String,
    source: String,
    revision: String,
}
fn envelope(bytes: &[u8], expected: &str, selection: &str) -> Result<Envelope> {
    check(
        bytes.len() <= MAX_METADATA && format!("sha256:{}", bundle::hash(bytes)) == expected,
        "OCI manifest digest or size mismatch",
    )?;
    let text = std::str::from_utf8(bytes).map_err(|_| Error::usage("Invalid OCI JSON encoding"))?;
    let m = input::bounded_json(text, MAX_METADATA)?;
    let exact = |v: &Value, names: &[&str]| {
        v.as_object()
            .is_some_and(|o| o.len() == names.len() && names.iter().all(|n| o.contains_key(*n)))
    };
    if m["schemaVersion"] != 2 || m["mediaType"] != MANIFEST || m["artifactType"] != ARTIFACT {
        return Err(Error::unsupported("gitstore.seed/v1 OCI artifact manifest"));
    }
    check(
        exact(
            &m,
            &[
                "schemaVersion",
                "mediaType",
                "artifactType",
                "config",
                "layers",
                "annotations",
            ],
        ),
        "unknown OCI envelope fields",
    )?;
    check(
        m["config"]
            == serde_json::json!({"mediaType":"application/vnd.oci.empty.v1+json","digest":EMPTY,"size":2}),
        "invalid empty OCI config",
    )?;
    let layers = m["layers"]
        .as_array()
        .filter(|v| v.len() == 1)
        .ok_or_else(|| Error::usage("Seed artifact requires exactly one layer"))?;
    let layer = &layers[0];
    check(
        exact(layer, &["mediaType", "digest", "size", "annotations"])
            && layer["mediaType"] == LAYER
            && layer["annotations"]
                == serde_json::json!({"org.opencontainers.image.title":"seed.tar.gz"}),
        "unsupported OCI layer",
    )?;
    let identity = layer["digest"]
        .as_str()
        .ok_or_else(|| Error::usage("Missing layer digest"))?;
    digest(identity)?;
    let bytes = layer["size"]
        .as_u64()
        .filter(|n| *n > 0 && *n <= MAX_ARCHIVE)
        .ok_or_else(|| Error::usage("Invalid OCI layer size"))?;
    let a = &m["annotations"];
    check(
        exact(
            a,
            &[
                "dev.gitstore.seed.selection",
                "org.opencontainers.image.licenses",
                "org.opencontainers.image.revision",
                "org.opencontainers.image.source",
                "org.opencontainers.image.version",
            ],
        ) && a["dev.gitstore.seed.selection"] == selection
            && a["org.opencontainers.image.licenses"] == "MIT",
        "OCI selection or attribution differs",
    )?;
    let version = a["org.opencontainers.image.version"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| Error::usage("Missing OCI dataset version"))?
        .to_owned();
    let source = a["org.opencontainers.image.source"]
        .as_str()
        .filter(|v| v.len() <= 1024)
        .ok_or_else(|| Error::usage("Missing OCI source attribution"))?
        .to_owned();
    let revision = a["org.opencontainers.image.revision"]
        .as_str()
        .filter(|v| {
            v.len() == 40
                && v.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        })
        .ok_or_else(|| Error::usage("Invalid OCI source revision"))?
        .to_owned();
    Ok(Envelope {
        layer: identity.into(),
        bytes,
        version,
        source,
        revision,
    })
}
async fn blob(
    client: &Client,
    reference: &Reference,
    identity: &str,
    size: u64,
    path: &Path,
    end: Instant,
) -> Result<()> {
    deadline(end)?;
    let mut stream = client
        .pull_blob_stream(reference, identity)
        .await
        .map_err(|e| oci_error(e, end))?;
    check(
        stream.content_length.is_none_or(|n| n == size),
        "OCI content length differs from descriptor",
    )?;
    let mut file = io(File::create(path))?;
    let mut total = 0;
    while let Some(chunk) = stream.next().await {
        deadline(end)?;
        let chunk = chunk.map_err(|_| failed(end))?;
        total += chunk.len() as u64;
        check(total <= size, "OCI blob exceeds descriptor size")?;
        io(file.write_all(&chunk))?;
    }
    check(total == size, "OCI blob size differs from descriptor")?;
    io(file.flush())
}
/// Acquire and verify content without mutating any GitStore target.
pub fn acquire(args: &SeedArgs, end: Instant) -> Result<Package> {
    let (known_archive, known_manifest, _) = bundle::identities(&args.selection)?;
    if let Some(path) = &args.archive {
        let expected = args
            .expected_archive_digest
            .clone()
            .unwrap_or_else(|| format!("sha256:{known_archive}"));
        let mut package = bundle::verify(path, digest(&expected)?, &args.selection, end)?;
        if expected == format!("sha256:{known_archive}") {
            package.manifest_digest = Some(format!("sha256:{known_manifest}"));
        }
        return Ok(package);
    }
    check(
        !args.offline || args.cache_dir.is_some(),
        "--offline requires --cache-dir or --archive",
    )?;
    let text = args
        .package
        .clone()
        .unwrap_or_else(|| format!("ghcr.io/gitstore-dev/data:0.1.0-{}", args.selection));
    check(
        !text.contains("://")
            && text.split('/').count() >= 2
            && (text
                .split('/')
                .next()
                .is_some_and(|h| h.contains('.') || h.contains(':') || h == "localhost")),
        "use an explicit registry/repository OCI reference",
    )?;
    let mut reference: Reference = text
        .parse()
        .map_err(|_| Error::usage("Invalid explicit OCI reference"))?;
    let expected = args
        .expected_manifest_digest
        .clone()
        .or_else(|| reference.digest().map(Into::into))
        .unwrap_or_else(|| format!("sha256:{known_manifest}"));
    digest(&expected)?;
    check(
        reference.digest().is_none_or(|d| d == expected),
        "OCI reference and approved digest differ",
    )?;
    let scheme = if args.registry_allow_loopback_http {
        "http"
    } else {
        "https"
    };
    let registry = origin(
        &format!("{scheme}://{}", reference.resolve_registry()),
        args.registry_allow_loopback_http,
    )?;
    let token = args
        .registry_token_origin
        .as_deref()
        .map(|s| origin(s, args.registry_allow_loopback_http))
        .transpose()?;
    let cache = args.cache_dir.as_deref().map(Cache::open).transpose()?;
    let stage = bundle::temporary()?;
    let manifest_path = stage.path().join("manifest.json");
    let archive_path = stage.path().join("seed.tar.gz");
    let cached_manifest = cache
        .as_ref()
        .map(|c| c.path(&expected, "json"))
        .transpose()?;
    let mut raw = if let Some(path) = cached_manifest.filter(|p| p.exists()) {
        let mut data = Vec::new();
        io(io(File::open(path))?
            .take(MAX_METADATA as u64 + 1)
            .read_to_end(&mut data))?;
        check(data.len() <= MAX_METADATA, "cached manifest exceeds bound")?;
        data
    } else {
        Vec::new()
    };
    let cached = !raw.is_empty();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| registry_error())?;
    let policy = Policy {
        registry,
        token,
        http: args.registry_allow_loopback_http,
        end,
        requests: Arc::new(AtomicUsize::new(0)),
    };
    let auth = if args.offline {
        RegistryAuth::Anonymous
    } else {
        authentication(args.registry_credentials.as_deref(), &policy.registry)?
    };
    // On resume use the immutable trusted identity, never a possibly moved tag.
    if args.resume || args.offline || cached {
        reference = Reference::with_digest(
            reference.registry().into(),
            reference.repository().into(),
            expected.clone(),
        );
    }
    let client = policy.client()?;
    if raw.is_empty() {
        check(
            !args.offline,
            "approved manifest is unavailable in the offline cache",
        )?;
        let (bytes, reported) = runtime.block_on(async {
            tokio::time::timeout(
                end.saturating_duration_since(Instant::now()),
                client.pull_manifest_raw(&reference, &auth, &[MANIFEST]),
            )
            .await
            .map_err(|_| Error::deadline())?
            .map_err(|e| oci_error(e, end))
        })?;
        check(reported == expected, "registry manifest identity differs")?;
        raw = bytes.to_vec();
    }
    let e = envelope(&raw, &expected, &args.selection)?;
    let cached_archive = cache
        .as_ref()
        .map(|c| c.path(&e.layer, "tar.gz"))
        .transpose()?;
    let source = if let Some(path) = cached_archive.filter(|p| p.exists()) {
        path
    } else {
        check(
            !args.offline,
            "approved archive is unavailable in the offline cache",
        )?;
        // Even a cached manifest needs current registry authentication for blobs.
        runtime.block_on(async {
            client
                .store_auth_if_needed(reference.resolve_registry(), &auth)
                .await;
            let config = stage.path().join("config.json");
            blob(&client, &reference, EMPTY, 2, &config, end).await?;
            check(io(fs::read(config))? == b"{}", "OCI config bytes differ")?;
            blob(&client, &reference, &e.layer, e.bytes, &archive_path, end).await
        })?;
        archive_path
    };
    check(
        io(fs::metadata(&source))?.len() == e.bytes,
        "cached archive descriptor size differs",
    )?;
    let mut package = bundle::verify(&source, digest(&e.layer)?, &args.selection, end)?;
    check(
        package.version == e.version,
        "OCI and payload dataset versions differ",
    )?;
    let metadata = io(fs::read_to_string(package.root.path().join("bundle.json")))?;
    let metadata = input::bounded_json(&metadata, 64 * 1024 * 1024)?;
    check(
        metadata["source"]["repository"] == e.source && metadata["source"]["commit"] == e.revision,
        "OCI and payload source attribution differ",
    )?;
    package.manifest_digest = Some(expected.clone());
    if let Some(cache) = cache {
        deadline(end)?;
        io(fs::write(&manifest_path, &raw))?;
        cache.put(&e.layer, "tar.gz", &source)?;
        cache.put(&expected, "json", &manifest_path)?;
    }
    Ok(package)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use serde_json::json;
    use std::{
        io::Cursor,
        os::unix::fs::PermissionsExt,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
        },
        thread,
    };
    use tiny_http::{Header, Response, Server, StatusCode};

    struct State {
        archive: Vec<u8>,
        manifest: Vec<u8>,
        changed: Option<Vec<u8>>,
        paths: Vec<(String, Option<String>)>,
        basic: bool,
        realm: Option<String>,
        broken: bool,
        config: Vec<u8>,
    }
    struct Registry {
        url: String,
        state: Arc<Mutex<State>>,
        stop: Arc<AtomicBool>,
        worker: Option<thread::JoinHandle<()>>,
    }
    fn manifest(archive: &[u8]) -> Vec<u8> {
        serde_json::to_vec(&json!({"schemaVersion":2,"mediaType":MANIFEST,"artifactType":ARTIFACT,
            "config":{"mediaType":"application/vnd.oci.empty.v1+json","digest":EMPTY,"size":2},
            "layers":[{"mediaType":LAYER,"digest":format!("sha256:{}",bundle::hash(archive)),"size":archive.len(),"annotations":{"org.opencontainers.image.title":"seed.tar.gz"}}],
            "annotations":{"dev.gitstore.seed.selection":"starter","org.opencontainers.image.licenses":"MIT","org.opencontainers.image.source":"https://github.com/gitstore-dev/data","org.opencontainers.image.revision":"a".repeat(40),"org.opencontainers.image.version":"0.1.0"}})).unwrap()
    }
    impl Registry {
        fn new() -> Self {
            let server = Server::http("127.0.0.1:0").unwrap();
            let url = format!("http://{}", server.server_addr());
            let archive = bundle::tests::archive(bundle::tests::files());
            let manifest = manifest(&archive);
            let state = Arc::new(Mutex::new(State {
                archive,
                manifest,
                changed: None,
                paths: Vec::new(),
                basic: false,
                realm: None,
                broken: false,
                config: b"{}".to_vec(),
            }));
            let stop = Arc::new(AtomicBool::new(false));
            let s = state.clone();
            let stopping = stop.clone();
            let worker = thread::spawn(move || {
                while !stopping.load(Ordering::SeqCst) {
                    let Some(request) = server.recv_timeout(Duration::from_millis(20)).unwrap()
                    else {
                        continue;
                    };
                    let path = request.url().to_owned();
                    let auth = request
                        .headers()
                        .iter()
                        .find(|h| h.field.equiv("Authorization"))
                        .map(|h| h.value.as_str().to_owned());
                    let mut state = s.lock().unwrap();
                    state.paths.push((path.clone(), auth.clone()));
                    let mut response = Response::from_data(Vec::new());
                    if path == "/v2/" {
                        if let Some(realm) = &state.realm {
                            response = response.with_status_code(401).with_header(
                                Header::from_bytes(
                                    "WWW-Authenticate",
                                    format!("Bearer realm=\"{realm}\",service=\"fixture\""),
                                )
                                .unwrap(),
                            );
                        } else if state.basic {
                            response = response.with_status_code(401).with_header(
                                Header::from_bytes("WWW-Authenticate", "Basic realm=\"fixture\"")
                                    .unwrap(),
                            );
                        }
                    } else if path.starts_with("/token") {
                        response = Response::from_data(
                            br#"{"token":"fixture-bearer","expires_in":300}"#.to_vec(),
                        );
                    } else if (state.basic && auth.as_deref() != Some("Basic dTpw"))
                        || (state.realm.is_some()
                            && auth.as_deref() != Some("Bearer fixture-bearer"))
                    {
                        response = response.with_status_code(401);
                    } else if path.contains("/manifests/") {
                        let data = if path.ends_with(":test") || path.ends_with("/test") {
                            state.changed.as_ref().unwrap_or(&state.manifest)
                        } else {
                            &state.manifest
                        };
                        response = Response::from_data(data.clone())
                            .with_header(Header::from_bytes("Content-Type", MANIFEST).unwrap())
                            .with_header(
                                Header::from_bytes(
                                    "Docker-Content-Digest",
                                    format!("sha256:{}", bundle::hash(data)),
                                )
                                .unwrap(),
                            );
                    } else if path.ends_with(EMPTY) {
                        response = Response::from_data(state.config.clone());
                    } else if path.contains("/blobs/") {
                        let size = state.archive.len();
                        let bytes = if state.broken {
                            state.archive[..size / 2].to_vec()
                        } else {
                            state.archive.clone()
                        };
                        response = Response::new(
                            StatusCode(200),
                            Vec::new(),
                            Cursor::new(bytes),
                            Some(size),
                            None,
                        );
                    } else {
                        response = response.with_status_code(404);
                    }
                    drop(state);
                    let _ = request.respond(response);
                }
            });
            Self {
                url,
                state,
                stop,
                worker: Some(worker),
            }
        }
        fn args(&self) -> SeedArgs {
            let expected = format!(
                "sha256:{}",
                bundle::hash(&self.state.lock().unwrap().manifest)
            );
            let cli = crate::cli::Cli::parse_from([
                "gs",
                "seed",
                "--dry-run",
                "--author-name",
                "Operator",
                "--author-email",
                "operator@example.test",
                "--package",
                &format!("{}/seed:test", self.url.trim_start_matches("http://")),
                "--expected-manifest-digest",
                &expected,
                "--registry-allow-loopback-http",
            ]);
            let crate::cli::Command::Seed(args) = cli.command else {
                panic!()
            };
            args
        }
    }
    impl Drop for Registry {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            self.worker.take().unwrap().join().unwrap();
        }
    }
    fn acquire_test(args: &SeedArgs) -> Result<Package> {
        acquire(args, Instant::now() + Duration::from_secs(8))
    }
    fn secret(root: &Path, registry: &Registry, password: &str) -> PathBuf {
        let path = root.join("credential.json");
        fs::write(&path,serde_json::to_vec(&json!({"registry":registry.url,"account":"reader","username":"u","password":password})).unwrap()).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        path
    }
    #[test]
    fn registry_archive_and_cache_share_identity_and_offline_makes_no_requests() {
        let registry = Registry::new();
        let root = bundle::temporary().unwrap();
        let mut args = registry.args();
        args.cache_dir = Some(root.path().join("cache"));
        let package = acquire_test(&args).unwrap();
        assert_eq!(package.records.len(), 3);
        let archive = root.path().join("seed.tar.gz");
        fs::write(&archive, &registry.state.lock().unwrap().archive).unwrap();
        let mut local = registry.args();
        local.package = None;
        local.archive = Some(archive);
        local.registry_allow_loopback_http = false;
        local.expected_manifest_digest = None;
        local.expected_archive_digest = Some(package.archive_digest.clone());
        let offline_archive = acquire_test(&local).unwrap();
        assert_eq!(offline_archive.archive_digest, package.archive_digest);
        assert_eq!(offline_archive.records, package.records);
        assert_eq!(offline_archive.manifest_digest, None); // Standalone custom archives cannot prove an OCI envelope.
        args.offline = true;
        let before = registry.state.lock().unwrap().paths.len();
        let cached = acquire_test(&args).unwrap();
        assert_eq!(cached.manifest_digest, package.manifest_digest);
        assert_eq!(registry.state.lock().unwrap().paths.len(), before);
        fs::write(
            args.cache_dir.as_ref().unwrap().join(format!(
                "{}.tar.gz",
                digest(&package.archive_digest).unwrap()
            )),
            b"tampered",
        )
        .unwrap();
        assert!(acquire_test(&args).is_err());
    }
    #[test]
    fn private_registry_credentials_are_explicit_origin_scoped_and_errors_are_safe() {
        let registry = Registry::new();
        registry.state.lock().unwrap().basic = true;
        let root = bundle::temporary().unwrap();
        let mut args = registry.args();
        assert!(acquire_test(&args).is_err());
        args.registry_credentials = Some(secret(root.path(), &registry, "p"));
        assert_eq!(acquire_test(&args).unwrap().records.len(), 3);
        args.cache_dir = Some(root.path().join("cache"));
        let cached = acquire_test(&args).unwrap();
        fs::remove_file(args.cache_dir.as_ref().unwrap().join(format!(
            "{}.tar.gz",
            digest(&cached.archive_digest).unwrap()
        )))
        .unwrap();
        assert_eq!(acquire_test(&args).unwrap().records.len(), 3);
        args.cache_dir = None;
        args.registry_credentials = Some(secret(root.path(), &registry, "wrong-secret"));
        let error = acquire_test(&args).err().unwrap();
        assert_eq!(error.code, "CREDENTIAL");
        assert!(!error.message.contains("wrong-secret"));
        assert!(!error.message.contains(&registry.url));
        let foreign = Registry::new();
        args.registry_credentials = Some(secret(root.path(), &foreign, "p"));
        let before = registry.state.lock().unwrap().paths.len();
        assert!(acquire_test(&args).is_err());
        assert_eq!(registry.state.lock().unwrap().paths.len(), before);
    }
    #[test]
    fn separate_token_service_requires_explicit_origin_permission() {
        let registry = Registry::new();
        let token = Registry::new();
        let root = bundle::temporary().unwrap();
        registry.state.lock().unwrap().realm = Some(format!("{}/token", token.url));
        let mut args = registry.args();
        args.registry_credentials = Some(secret(root.path(), &registry, "p"));
        assert!(acquire_test(&args).is_err());
        assert!(token.state.lock().unwrap().paths.is_empty());
        args.registry_token_origin = Some(token.url.clone());
        assert_eq!(acquire_test(&args).unwrap().records.len(), 3);
        assert!(
            token
                .state
                .lock()
                .unwrap()
                .paths
                .iter()
                .any(|(_, a)| a.as_deref() == Some("Basic dTpw"))
        );
        assert!(
            registry
                .state
                .lock()
                .unwrap()
                .paths
                .iter()
                .any(|(_, a)| a.as_deref() == Some("Bearer fixture-bearer"))
        );
        let credential = args.registry_credentials.as_ref().unwrap();
        fs::write(
            credential,
            serde_json::to_vec(
                &json!({"registry":registry.url,"account":"reader","token":"fixture-bearer"}),
            )
            .unwrap(),
        )
        .unwrap();
        args.registry_token_origin = None;
        let before = token.state.lock().unwrap().paths.len();
        assert_eq!(acquire_test(&args).unwrap().records.len(), 3);
        assert_eq!(token.state.lock().unwrap().paths.len(), before);
    }
    #[test]
    fn resume_and_digest_references_do_not_follow_changed_tags() {
        let registry = Registry::new();
        let mut args = registry.args();
        let first = acquire_test(&args).unwrap();
        let original = registry.state.lock().unwrap().manifest.clone();
        let mut changed: Value = serde_json::from_slice(&original).unwrap();
        changed["annotations"]["org.opencontainers.image.version"] = json!("2.0.0");
        registry.state.lock().unwrap().changed = Some(serde_json::to_vec(&changed).unwrap());
        assert!(acquire_test(&args).is_err());
        args.resume = true;
        let before = registry.state.lock().unwrap().paths.len();
        assert_eq!(
            acquire_test(&args).unwrap().archive_digest,
            first.archive_digest
        );
        assert!(
            registry.state.lock().unwrap().paths[before..]
                .iter()
                .all(|(p, _)| !p.ends_with("/test"))
        );
        args.resume = false;
        args.package = Some(format!(
            "{}/seed@{}",
            registry.url.trim_start_matches("http://"),
            first.manifest_digest.unwrap()
        ));
        assert!(acquire_test(&args).is_ok());
    }
    #[test]
    fn tampered_layers_config_unknown_envelopes_and_interrupted_downloads_never_publish() {
        for case in ["layer", "config", "index", "interrupted"] {
            let registry = Registry::new();
            let root = bundle::temporary().unwrap();
            let mut args = registry.args();
            args.cache_dir = Some(root.path().join("cache"));
            {
                let mut s = registry.state.lock().unwrap();
                match case {
                    "layer" => s.archive[12] ^= 1,
                    "config" => s.config = b"[]".to_vec(),
                    "index" => {
                        let mut m: Value = serde_json::from_slice(&s.manifest).unwrap();
                        m["mediaType"] = json!("application/vnd.oci.image.index.v1+json");
                        s.manifest = serde_json::to_vec(&m).unwrap();
                        args.expected_manifest_digest =
                            Some(format!("sha256:{}", bundle::hash(&s.manifest)));
                    }
                    _ => s.broken = true,
                }
            }
            assert!(acquire_test(&args).is_err(), "{case}");
            assert_eq!(
                fs::read_dir(args.cache_dir.unwrap()).unwrap().count(),
                1,
                "{case}"
            );
        }
    }
    #[test]
    fn cache_unknown_files_exposure_links_and_limits_fail_without_deletion() {
        for case in ["unknown", "exposed", "link", "count", "bytes"] {
            let root = bundle::temporary().unwrap();
            let directory = root.path().join("cache");
            let cache = Cache::open(&directory).unwrap();
            drop(cache);
            let file = directory.join(format!("{}.tar.gz", "a".repeat(64)));
            fs::write(&file, b"one").unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
            match case {
                "unknown" => {
                    fs::write(directory.join("keep-me"), b"unrelated").unwrap();
                }
                "exposed" => fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap(),
                "link" => fs::hard_link(&file, root.path().join("other")).unwrap(),
                "count" => {
                    for i in 0..9 {
                        let p = directory.join(format!("{i:064x}.json"));
                        fs::write(&p, b"{}").unwrap();
                        fs::set_permissions(p, fs::Permissions::from_mode(0o600)).unwrap();
                    }
                }
                _ => {
                    File::options()
                        .write(true)
                        .open(&file)
                        .unwrap()
                        .set_len(MAX_ARCHIVE + 1)
                        .unwrap();
                }
            }
            assert!(Cache::open(&directory).is_err(), "{case}");
            assert!(file.exists());
        }
    }
    #[test]
    fn default_is_starter_and_invalid_offline_requests_do_not_contact_registries() {
        let registry = Registry::new();
        let mut args = registry.args();
        args.offline = true;
        assert!(acquire_test(&args).is_err());
        assert!(registry.state.lock().unwrap().paths.is_empty());
        assert_eq!(args.selection, "starter");
        args.offline = false;
        args.expected_manifest_digest = Some("sha256:INVALID".into());
        assert!(acquire_test(&args).is_err());
        assert!(registry.state.lock().unwrap().paths.is_empty());
    }
    #[test]
    fn streaming_metadata_bounds_and_cross_origin_redirect_credential_stripping() {
        use http_body_util::BodyExt;
        for redirect in [false, true] {
            let target = Registry::new();
            let server = Server::http("127.0.0.1:0").unwrap();
            let url = format!("http://{}", server.server_addr());
            let location = format!("{}/v2/seed/blobs/sha256:{}", target.url, "a".repeat(64));
            let worker = thread::spawn(move || {
                let request = server
                    .recv_timeout(Duration::from_secs(3))
                    .unwrap()
                    .unwrap();
                let response = if redirect {
                    Response::from_data(Vec::new())
                        .with_status_code(307)
                        .with_header(Header::from_bytes("Location", location).unwrap())
                } else {
                    Response::new(
                        StatusCode(200),
                        Vec::new(),
                        Cursor::new(vec![b'x'; MAX_METADATA + 1]),
                        None,
                        None,
                    )
                    .with_chunked_threshold(1)
                };
                let _ = request.respond(response);
            });
            let policy = Policy {
                registry: Url::parse(&url).unwrap(),
                token: None,
                http: true,
                end: Instant::now() + Duration::from_secs(5),
                requests: Arc::new(AtomicUsize::new(0)),
            };
            crate::initialize_http_tls();
            let http = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap();
            let mut request = transport::Request::new(transport::Body::empty());
            *request.uri_mut() = format!(
                "{url}/v2/seed/{}/sha256:{}",
                if redirect { "blobs" } else { "manifests" },
                "a".repeat(64)
            )
            .parse()
            .unwrap();
            request.headers_mut().insert(
                reqwest::header::AUTHORIZATION,
                reqwest::header::HeaderValue::from_static("Bearer private-registry-secret"),
            );
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let result = rt.block_on(async {
                let response = policy.send(http, request).await?;
                response
                    .into_body()
                    .collect()
                    .await
                    .map_err(|e| -> transport::BoxError { e })
            });
            if redirect {
                assert!(result.is_ok());
                assert!(
                    target
                        .state
                        .lock()
                        .unwrap()
                        .paths
                        .iter()
                        .all(|(_, auth)| auth.is_none())
                );
                assert!(!target.state.lock().unwrap().paths.is_empty());
            } else {
                assert!(result.is_err());
            }
            worker.join().unwrap();
        }
    }
    #[test]
    fn unapproved_destinations_and_expired_deadlines_fail_before_transport() {
        let registry = Registry::new();
        let policy = Policy {
            registry: Url::parse(&registry.url).unwrap(),
            token: None,
            http: true,
            end: Instant::now() - Duration::from_secs(1),
            requests: Arc::new(AtomicUsize::new(0)),
        };
        assert!(!policy.initial(&Url::parse("https://unapproved.example/token").unwrap()));
        assert!(!safe_url(
            &Url::parse("http://registry.example/token").unwrap(),
            true
        ));
        assert!(!safe_url(
            &Url::parse("https://user:secret@registry.example/token").unwrap(),
            false
        ));
        let mut request = transport::Request::new(transport::Body::empty());
        *request.uri_mut() = format!("{}/v2/", registry.url).parse().unwrap();
        crate::initialize_http_tls();
        let http = reqwest::Client::new();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        assert!(rt.block_on(policy.send(http, request)).is_err());
        assert!(registry.state.lock().unwrap().paths.is_empty());
    }
    #[test]
    #[ignore = "Downloads the pinned published starter and full artifacts anonymously from GHCR"]
    fn published_ghcr_selections_match_release_archives() {
        let cli = crate::cli::Cli::parse_from([
            "gs",
            "seed",
            "--dry-run",
            "--author-name",
            "Operator",
            "--author-email",
            "operator@example.test",
        ]);
        let crate::cli::Command::Seed(mut args) = cli.command else {
            panic!()
        };
        for selection in ["starter", "full"] {
            args.selection = selection.into();
            let package = acquire(&args, Instant::now() + Duration::from_secs(300)).unwrap();
            assert_eq!(
                package.records.len(),
                bundle::identities(selection).unwrap().2
            );
            assert_eq!(
                package.archive_digest,
                format!("sha256:{}", bundle::identities(selection).unwrap().0)
            );
        }
    }
    #[test]
    #[ignore = "Requires the pinned data-repository seed-v1 fixture; set GITSTORE_SEED_V1_FIXTURE"]
    fn upstream_v1_fixture_matches_the_committed_digest_vectors() {
        let root = PathBuf::from(std::env::var("GITSTORE_SEED_V1_FIXTURE").unwrap());
        let manifest = fs::read(root.join("manifest.json")).unwrap();
        let expected = "sha256:cd73db1e947a3d78ad44f80e57dbf676badbf484f81ddbe8ce441d1d8acd8c4e";
        let e = envelope(&manifest, expected, "fixture-gift-cards").unwrap();
        assert_eq!(
            e.layer,
            "sha256:787926d556c500ac2abc6da1c556ff44333802c90e53038c2e023d4b5d32350e"
        );
        assert_eq!(e.bytes, 5344);
        let package = bundle::verify(
            &root.join("seed.tar.gz"),
            digest(&e.layer).unwrap(),
            "fixture-gift-cards",
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(package.records.len(), 3);
        assert_eq!(package.version, "0.0.0-fixture");
    }
}
