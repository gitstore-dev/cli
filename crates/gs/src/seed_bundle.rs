//! Fixed, reviewed v0.1.0 release reader. No registry/catalogue credentials cross.
use crate::{
    error::{Error, Result},
    input,
};
use ring::digest::{Context, SHA256};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    time::Instant,
};

pub const API: &str = "catalog.gitstore.dev/v1beta1";
const MAX_ARCHIVE: u64 = 128 * 1024 * 1024;
const MAX_TAR: u64 = 640 * 1024 * 1024;
const MAX_FILES: usize = 70_000;
const MAX_BYTES: u64 = 512 * 1024 * 1024;
pub(crate) fn temporary() -> Result<tempfile::TempDir> {
    use std::os::unix::fs::PermissionsExt;
    io(tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir())
}
pub fn hash(bytes: &[u8]) -> String {
    hex(ring::digest::digest(&SHA256, bytes).as_ref())
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn invalid(message: &str) -> Error {
    Error::usage(&format!("Invalid seed package: {message}"))
}
fn io<T>(result: std::io::Result<T>) -> Result<T> {
    result.map_err(|_| invalid("cannot read or stage package"))
}
pub fn check(condition: bool, message: &str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(invalid(message))
    }
}
pub fn deadline(end: Instant) -> Result<()> {
    if Instant::now() >= end {
        Err(Error::deadline())
    } else {
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub id: String,
    pub name: String,
    pub title: String,
    pub parent: Option<String>,
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}
pub struct Package {
    pub root: tempfile::TempDir,
    pub records: Vec<Record>,
    pub archive_digest: String,
    pub manifest_digest: String,
    pub selection: String,
}
pub fn identities(selection: &str) -> Result<(&'static str, &'static str, usize)> {
    match selection {
        "starter" => Ok((
            "a0881f0591007f41b55e8e5bb3543d2326cbb4800a0bb1a51191fbf7c6c58039",
            "75ce847c0c1b6a06d696954d3feb7a54f7cae2387769c0f7afa7d6048d61556d",
            266,
        )),
        "full" => Ok((
            "e7e985090fa68f34faa6420e0279bbc8f4e2336107845d0f899fae6d093c8fd4",
            "f84d909ee3943d9846b46ac669201b148c14f52f17925406ab7514de7831700c",
            64292,
        )),
        _ => Err(Error::usage("Select starter or full")),
    }
}
pub fn acquire(selection: &str, archive: Option<&Path>, end: Instant) -> Result<Package> {
    let (expected, manifest, count) = identities(selection)?;
    let temporary = temporary()?;
    let downloaded = temporary.path().join("seed.tar.gz");
    let source = if let Some(path) = archive {
        path
    } else {
        crate::initialize_http_tls();
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| Error::remote("Cannot initialize seed download"))?;
        let mut url = url::Url::parse(&format!("https://github.com/gitstore-dev/data/releases/download/v0.1.0/gitstore-categories-0.1.0-{selection}.tar.gz")).unwrap();
        let mut output = io(File::create(&downloaded))?;
        for attempt in 0..=3 {
            deadline(end)?;
            let mut response = client
                .get(url.clone())
                .timeout(end.saturating_duration_since(Instant::now()))
                .send()
                .map_err(|_| Error::remote("Seed download failed; retry or supply --archive"))?;
            if response.status().is_redirection() {
                check(attempt < 3, "too many release redirects")?;
                let next = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| url.join(v).ok())
                    .ok_or_else(|| invalid("invalid release redirect"))?;
                check(
                    next.scheme() == "https"
                        && next.username().is_empty()
                        && next.password().is_none()
                        && next.port_or_known_default() == Some(443)
                        && matches!(
                            next.host_str(),
                            Some(
                                "github.com"
                                    | "release-assets.githubusercontent.com"
                                    | "objects.githubusercontent.com"
                            )
                        ),
                    "unsafe release redirect",
                )?;
                url = next;
                continue;
            }
            if !response.status().is_success() {
                return Err(Error::remote("Published seed archive unavailable"));
            }
            check(
                response.content_length().is_none_or(|n| n <= MAX_ARCHIVE),
                "compressed size exceeds limit",
            )?;
            let size = io(std::io::copy(
                &mut response.by_ref().take(MAX_ARCHIVE + 1),
                &mut output,
            ))?;
            check(size <= MAX_ARCHIVE, "compressed size exceeds limit")?;
            break;
        }
        downloaded.as_path()
    };
    let mut package = verify(source, expected, selection, end)?;
    check(
        package.records.len() == count,
        "published resource count differs",
    )?;
    package.manifest_digest = format!("sha256:{manifest}");
    Ok(package)
}

fn path_limit(path: &str) -> Result<u64> {
    if matches!(path, "bundle.json" | "dataset.json") {
        return Ok(64 * 1024 * 1024);
    }
    if matches!(path, "LICENSE" | "LICENSE-SHOPIFY") {
        return Ok(65536);
    }
    let parts: Vec<_> = path.split('/').collect();
    check(
        parts.len() == 3
            && parts[0] == "categories"
            && parts[1].len() == 2
            && parts[1].bytes().all(|c| c.is_ascii_lowercase()),
        "unsafe package path",
    )?;
    let id = parts[2]
        .strip_suffix(".md")
        .ok_or_else(|| invalid("unexpected file"))?;
    check(
        id.split('-').next() == Some(parts[1])
            && id
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'),
        "unsafe category path",
    )?;
    Ok(1024 * 1024)
}
fn octal(data: &[u8]) -> Result<u64> {
    let value = std::str::from_utf8(data)
        .map_err(|_| invalid("non-ASCII tar number"))?
        .trim_matches(['\0', ' ']);
    u64::from_str_radix(value, 8).map_err(|_| invalid("invalid tar number"))
}
pub(crate) fn tar_header(name: &str, size: u64) -> Result<[u8; 512]> {
    check(name.len() <= 100, "tar path exceeds v1 header")?;
    let mut header = [0u8; 512];
    header[..name.len()].copy_from_slice(name.as_bytes());
    header[100..108].copy_from_slice(b"0000644\0");
    header[108..116].copy_from_slice(b"0000000\0");
    header[116..124].copy_from_slice(b"0000000\0");
    header[124..136].copy_from_slice(format!("{size:011o}\0").as_bytes());
    header[136..148].copy_from_slice(b"00000000000\0");
    header[148..156].fill(b' ');
    header[156] = b'0';
    header[257..265].copy_from_slice(b"ustar\x0000");
    let sum: u64 = header.iter().map(|b| *b as u64).sum();
    header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    Ok(header)
}
fn snapshot(archive: &Path, expected: &str, end: Instant) -> Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = io(fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(archive))?;
    check(
        io(file.metadata())?.is_file(),
        "archive must be an ordinary file",
    )?;
    let mut hasher = Context::new(&SHA256);
    let mut owned = io(tempfile::tempfile())?;
    let mut size = 0u64;
    let mut chunk = [0u8; 65536];
    loop {
        deadline(end)?;
        let n = io(file.read(&mut chunk))?;
        if n == 0 {
            break;
        }
        size += n as u64;
        check(size <= MAX_ARCHIVE, "compressed size exceeds limit")?;
        hasher.update(&chunk[..n]);
        io(owned.write_all(&chunk[..n]))?;
    }
    check(
        hex(hasher.finish().as_ref()) == expected,
        "archive checksum mismatch",
    )?;
    use std::io::{Seek, SeekFrom};
    io(owned.seek(SeekFrom::Start(0)))?;
    Ok(owned)
}
pub fn verify(archive: &Path, expected: &str, selection: &str, end: Instant) -> Result<Package> {
    use std::io::{Seek, SeekFrom};
    // Hash and decompress the same owned snapshot, even if an input file changes.
    let mut file = snapshot(archive, expected, end)?;
    let mut chunk = [0u8; 65536];
    let mut gzip_header = [0; 10];
    io(file.read_exact(&mut gzip_header))?;
    check(
        gzip_header == [31, 139, 8, 0, 0, 0, 0, 0, 2, 255],
        "noncanonical gzip header",
    )?;
    io(file.seek(SeekFrom::Start(0)))?;
    let mut decoder = flate2::bufread::GzDecoder::new(BufReader::new(file));
    let root = temporary()?;
    let mut files = BTreeMap::new();
    let mut total = 0u64;
    let mut tar_bytes = 0u64;
    let mut order = Vec::new();
    loop {
        deadline(end)?;
        let mut header = [0u8; 512];
        io(decoder.read_exact(&mut header))?;
        tar_bytes += 512;
        if header == [0u8; 512] {
            let mut tail = [0u8; 512];
            io(decoder.read_exact(&mut tail))?;
            tar_bytes += 512;
            check(tail == [0u8; 512], "missing tar end marker")?;
            loop {
                let n = io(decoder.read(&mut chunk))?;
                if n == 0 {
                    break;
                }
                tar_bytes += n as u64;
                check(
                    tar_bytes <= MAX_TAR && chunk[..n].iter().all(|b| *b == 0),
                    "invalid tar footer",
                )?;
            }
            check(
                tar_bytes.is_multiple_of(10240),
                "invalid tar record padding",
            )?;
            break;
        }
        let name_end = header[..100].iter().position(|b| *b == 0).unwrap_or(100);
        let path =
            std::str::from_utf8(&header[..name_end]).map_err(|_| invalid("invalid tar path"))?;
        let limit = path_limit(path)?;
        let length = octal(&header[124..136])?;
        check(length <= limit && length > 0, "empty or oversized file")?;
        check(
            header == tar_header(path, length)?,
            "unsafe or noncanonical tar header",
        )?;
        check(
            !files.contains_key(path) && files.len() < MAX_FILES,
            "duplicate path or file-count limit",
        )?;
        total += length;
        tar_bytes += length + (512 - length % 512) % 512;
        check(
            total <= MAX_BYTES && tar_bytes <= MAX_TAR,
            "expanded package exceeds bounds",
        )?;
        let mut content = vec![0u8; length as usize];
        io(decoder.read_exact(&mut content))?;
        let padding = (512 - length % 512) % 512;
        let mut pad = vec![0u8; padding as usize];
        io(decoder.read_exact(&mut pad))?;
        check(pad.iter().all(|b| *b == 0), "nonzero tar padding")?;
        let target = root.path().join(path);
        io(fs::create_dir_all(target.parent().unwrap()))?;
        io(fs::write(&target, &content))?;
        files.insert(
            path.to_owned(),
            json!({"path":path,"bytes":length,"sha256":hash(&content)}),
        );
        order.push(path.to_owned());
    }
    check(
        io(decoder.into_inner().fill_buf())?.is_empty(),
        "trailing gzip member or bytes",
    )?;
    check(
        order.first().map(String::as_str) == Some("bundle.json")
            && order[1..].windows(2).all(|p| p[0] < p[1]),
        "noncanonical tar ordering",
    )?;
    let read = |name| -> Result<Value> {
        let text = io(fs::read_to_string(root.path().join(name)))?;
        input::bounded_json(&text, 64 * 1024 * 1024)
    };
    let bundle = read("bundle.json")?;
    check(
        bundle["package_format"] == "gitstore.seed/v1",
        "unsupported package format",
    )?;
    keys(
        &bundle,
        &[
            "package_format",
            "dataset",
            "source",
            "requirements",
            "resources",
            "provenance",
            "licenses",
            "files",
            "file_count",
            "expanded_bytes",
        ],
    )?;
    check(
        bundle["dataset"]
            == json!({"name":"shopify-categories","version":"0.1.0","selection":selection,"metadata":"dataset.json"}),
        "dataset identity differs",
    )?;
    check(
        bundle["requirements"]
            == json!({"capabilities":["repository-scoped-namespace-inference"],"resource_apis":[API]}),
        "unsupported target requirements",
    )?;
    check(
        bundle["licenses"] == json!(["LICENSE", "LICENSE-SHOPIFY"]),
        "missing license notices",
    )?;
    check(
        bundle["file_count"] == files.len() && bundle["expanded_bytes"] == total,
        "declared totals differ",
    )?;
    let declared = bundle["files"]
        .as_array()
        .ok_or_else(|| invalid("missing file inventory"))?;
    let actual: Vec<_> = files
        .iter()
        .filter(|(p, _)| p.as_str() != "bundle.json")
        .map(|(_, v)| v.clone())
        .collect();
    check(*declared == actual, "file inventory/checksum mismatch")?;
    let metadata = read("dataset.json")?;
    check(
        metadata["dataset_version"] == "0.1.0" && metadata["selection"] == selection,
        "metadata identity mismatch",
    )?;
    let records: Vec<Record> = serde_json::from_value(metadata["inventory"].clone())
        .map_err(|_| invalid("invalid resource inventory"))?;
    check(
        !records.is_empty()
            && records.len() <= MAX_FILES
            && metadata["resources"] == records.len()
            && bundle["resources"]["resources"] == records.len(),
        "resource count mismatch",
    )?;
    let mut names = BTreeSet::new();
    let mut roots = 0;
    for record in &records {
        deadline(end)?;
        check(
            record.name == format!("shopify-{}", record.id) && names.insert(record.name.clone()),
            "duplicate or invalid resource name",
        )?;
        if let Some(parent) = &record.parent {
            check(
                parent != &record.name && names.contains(parent),
                "parent closure/order mismatch",
            )?;
        } else {
            roots += 1;
        }
        check(
            files.get(&record.path)
                == Some(&json!({"path":record.path,"bytes":record.bytes,"sha256":record.sha256})),
            "resource inventory mismatch",
        )?;
        check(
            record.path
                == format!(
                    "categories/{}/{}.md",
                    record.id.split('-').next().unwrap(),
                    record.id
                ),
            "resource path mismatch",
        )?;
        let text = io(fs::read_to_string(root.path().join(&record.path)))?;
        let (front, body) = document(&text)?;
        check(
            front["apiVersion"] == API && front["kind"] == "CategoryTaxonomy",
            "unsupported resource API/kind",
        )?;
        keys(&front, &["apiVersion", "kind", "metadata", "spec"])?;
        keys(&front["metadata"], &["name", "annotations"])?;
        check(
            front["metadata"]["name"] == record.name
                && front["spec"]["title"] == record.title
                && !record.title.trim().is_empty(),
            "resource title/name differs",
        )?;
        let expected_spec = match &record.parent {
            Some(parent) => {
                json!({"title":record.title,"parentRef":{"apiVersion":API,"kind":"CategoryTaxonomy","name":parent}})
            }
            None => json!({"title":record.title}),
        };
        check(
            front["spec"] == expected_spec && !body.trim().is_empty(),
            "resource spec/media/namespace mismatch",
        )?;
        check(
            front["metadata"]["annotations"]["taxonomy.shopify.com/id"]
                == format!("gid://shopify/TaxonomyCategory/{}", record.id),
            "source ID differs",
        )?;
        // Every local Markdown destination must name an included ordinary file.
        for rest in body.split("](").skip(1) {
            let target = rest.split(')').next().unwrap_or("");
            if !target.contains("://") {
                let mut path = PathBuf::from(&record.path);
                path.pop();
                for part in target.split('/') {
                    if part == ".." {
                        path.pop();
                    } else if part != "." {
                        path.push(part);
                    }
                }
                check(
                    path.to_str().is_some_and(|p| files.contains_key(p)),
                    "broken local navigation",
                )?;
            }
        }
    }
    check(
        files.len() == records.len() + 4
            && metadata["roots"] == roots
            && bundle["resources"]["roots"] == roots,
        "undeclared resources or root mismatch",
    )?;
    for name in ["LICENSE", "LICENSE-SHOPIFY"] {
        let text = io(fs::read_to_string(root.path().join(name)))?;
        check(
            text.contains("MIT") && text.contains("Permission is hereby granted"),
            "missing MIT notice",
        )?;
    }
    Ok(Package {
        root,
        records,
        archive_digest: format!("sha256:{expected}"),
        manifest_digest: String::new(),
        selection: selection.into(),
    })
}
fn keys(value: &Value, expected: &[&str]) -> Result<()> {
    check(
        value.as_object().is_some_and(|m| {
            m.len() == expected.len() && expected.iter().all(|k| m.contains_key(*k))
        }),
        "unexpected manifest fields",
    )
}
pub fn document(text: &str) -> Result<(Value, &str)> {
    let rest = text
        .strip_prefix("---\n")
        .ok_or_else(|| invalid("missing frontmatter"))?;
    let (yaml, body) = rest
        .split_once("\n---\n")
        .ok_or_else(|| invalid("unclosed frontmatter"))?;
    let value: Value = serde_saphyr::from_str(yaml).map_err(|_| invalid("invalid frontmatter"))?;
    Ok((value, body))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::{io::Write, time::Duration};
    pub(crate) fn fixture() -> Package {
        let root = tempfile::tempdir().unwrap();
        let mut records = Vec::new();
        for (id, parent) in [
            ("gc", None),
            ("gc-1", Some("shopify-gc")),
            ("gc-2", Some("shopify-gc")),
        ] {
            let name = format!("shopify-{id}");
            let path = format!("categories/gc/{id}.md");
            let mut spec = json!({"title":id});
            if let Some(parent) = parent {
                spec["parentRef"] =
                    json!({"apiVersion":API,"kind":"CategoryTaxonomy","name":parent});
            }
            let front = json!({"apiVersion":API,"kind":"CategoryTaxonomy","metadata":{"name":name,"annotations":{"taxonomy.shopify.com/id":format!("gid://shopify/TaxonomyCategory/{id}")}},"spec":spec});
            let text = format!(
                "---\n{}---\n\n# {id}\n\nFixture only.\n\n## Source\nMIT\n",
                serde_saphyr::to_string(&front).unwrap()
            );
            fs::create_dir_all(root.path().join("categories/gc")).unwrap();
            fs::write(root.path().join(&path), &text).unwrap();
            records.push(Record {
                id: id.into(),
                name,
                title: id.into(),
                parent: parent.map(Into::into),
                path,
                bytes: text.len() as u64,
                sha256: hash(text.as_bytes()),
            });
        }
        for path in ["LICENSE", "LICENSE-SHOPIFY"] {
            fs::write(
                root.path().join(path),
                "MIT License\nPermission is hereby granted\n",
            )
            .unwrap();
        }
        Package {
            root,
            records,
            archive_digest: format!("sha256:{}", "a".repeat(64)),
            manifest_digest: format!("sha256:{}", "b".repeat(64)),
            selection: "starter".into(),
        }
    }
    fn encoded(value: &Value) -> Vec<u8> {
        format!("{}\n", serde_json::to_string_pretty(value).unwrap()).into_bytes()
    }
    fn archive(files: BTreeMap<String, Vec<u8>>) -> Vec<u8> {
        let mut tar = Vec::new();
        for name in std::iter::once("bundle.json").chain(
            files
                .keys()
                .filter(|s| s.as_str() != "bundle.json")
                .map(String::as_str),
        ) {
            let data = &files[name];
            tar.extend_from_slice(&tar_header(name, data.len() as u64).unwrap());
            tar.extend_from_slice(data);
            tar.resize(tar.len().next_multiple_of(512), 0);
        }
        tar.resize(tar.len() + 1024, 0);
        tar.resize(tar.len().next_multiple_of(10240), 0);
        let mut gzip = flate2::GzBuilder::new()
            .mtime(0)
            .operating_system(255)
            .write(Vec::new(), flate2::Compression::best());
        gzip.write_all(&tar).unwrap();
        gzip.finish().unwrap()
    }
    fn files() -> BTreeMap<String, Vec<u8>> {
        let package = fixture();
        let mut files = BTreeMap::new();
        for path in package
            .records
            .iter()
            .map(|r| r.path.as_str())
            .chain(["LICENSE", "LICENSE-SHOPIFY"])
        {
            files.insert(
                path.into(),
                fs::read(package.root.path().join(path)).unwrap(),
            );
        }
        let metadata = json!({"dataset_version":"0.1.0","selection":"starter","inventory":package.records,"resources":3,"roots":1});
        files.insert("dataset.json".into(), encoded(&metadata));
        let inventory: Vec<_> = files
            .iter()
            .map(|(path, data)| json!({"path":path,"bytes":data.len(),"sha256":hash(data)}))
            .collect();
        let mut bundle = json!({"package_format":"gitstore.seed/v1","dataset":{"name":"shopify-categories","version":"0.1.0","selection":"starter","metadata":"dataset.json"},
            "source":{},"provenance":{},"requirements":{"capabilities":["repository-scoped-namespace-inference"],"resource_apis":[API]},
            "resources":{"resources":3,"roots":1},"licenses":["LICENSE","LICENSE-SHOPIFY"],"files":inventory,"file_count":files.len()+1,"expanded_bytes":0});
        let rest: usize = files.values().map(Vec::len).sum();
        loop {
            let total = rest + encoded(&bundle).len();
            if bundle["expanded_bytes"] == total {
                break;
            }
            bundle["expanded_bytes"] = json!(total);
        }
        files.insert("bundle.json".into(), encoded(&bundle));
        files
    }
    fn verify_bytes(data: &[u8]) -> Result<Package> {
        let temp = tempfile::NamedTempFile::new().unwrap();
        fs::write(temp.path(), data).unwrap();
        verify(
            temp.path(),
            &hash(data),
            "starter",
            Instant::now() + Duration::from_secs(10),
        )
    }
    #[test]
    fn native_archive_roundtrip_and_exact_bytes() {
        let input = files();
        let data = archive(input.clone());
        let verified = verify_bytes(&data).unwrap();
        assert_eq!(verified.records.len(), 3);
        for (path, bytes) in input {
            assert_eq!(fs::read(verified.root.path().join(path)).unwrap(), bytes);
        }
    }
    #[test]
    fn rejects_tampered_content_unknown_format_duplicate_names_and_unsafe_paths() {
        for case in ["tamper", "unknown", "duplicate", "path"] {
            let mut files = files();
            match case {
                "tamper" => {
                    files.insert("categories/gc/gc.md".into(), b"tampered".to_vec());
                }
                "unknown" => {
                    let mut b: Value = serde_json::from_slice(&files["bundle.json"]).unwrap();
                    b["package_format"] = json!("future/v2");
                    files.insert("bundle.json".into(), encoded(&b));
                }
                "duplicate" => {
                    let mut d: Value = serde_json::from_slice(&files["dataset.json"]).unwrap();
                    d["inventory"][1]["name"] = json!("shopify-gc");
                    files.insert("dataset.json".into(), encoded(&d));
                }
                _ => {
                    files.insert("../outside".into(), b"escape".to_vec());
                }
            }
            assert!(verify_bytes(&archive(files)).is_err(), "{case}");
        }
    }
    #[test]
    fn rejects_trailing_members_bad_hash_permissions_and_limits() {
        let input = archive(files());
        let mut trailing = input.clone();
        trailing.extend_from_slice(&input);
        assert!(verify_bytes(&trailing).is_err());
        let file = tempfile::NamedTempFile::new().unwrap();
        fs::write(file.path(), &input).unwrap();
        assert!(
            verify(
                file.path(),
                &"0".repeat(64),
                "starter",
                Instant::now() + Duration::from_secs(2)
            )
            .is_err()
        );
        assert!(verify(file.path(), &hash(&input), "starter", Instant::now()).is_err());
        for path in [
            "media/x.png",
            "categories/gc/../bad.md",
            "categories/GC/gc.md",
            "categories/gc/xx.md",
            "categories/gc/x.exe",
        ] {
            assert!(path_limit(path).is_err());
        }
        let mut header = tar_header("categories/gc/gc.md", 1).unwrap();
        header[156] = b'2';
        assert_ne!(header, tar_header("categories/gc/gc.md", 1).unwrap());
    }
    #[test]
    fn verified_snapshot_is_independent_of_later_source_changes() {
        let input = archive(files());
        let source = tempfile::NamedTempFile::new().unwrap();
        fs::write(source.path(), &input).unwrap();
        let mut verified = snapshot(
            source.path(),
            &hash(&input),
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap();
        fs::write(source.path(), b"replacement after hashing").unwrap();
        let mut bytes = Vec::new();
        verified.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, input);
    }
    #[test]
    #[ignore = "Contacts the public trusted v0.1.0 release; no catalogue credentials"]
    fn published_online_starter_is_pinned() {
        let package = acquire("starter", None, Instant::now() + Duration::from_secs(60)).unwrap();
        assert_eq!(package.records.len(), 266);
        assert_eq!(
            package.manifest_digest,
            format!("sha256:{}", identities("starter").unwrap().1)
        );
    }
    #[test]
    #[ignore = "Requires downloaded published v0.1.0 archives; set GITSTORE_SEED_ARCHIVES"]
    fn published_v010_starter_and_full_are_compatible() {
        let directory = std::env::var("GITSTORE_SEED_ARCHIVES").unwrap();
        for selection in ["starter", "full"] {
            let path =
                Path::new(&directory).join(format!("gitstore-categories-0.1.0-{selection}.tar.gz"));
            let package = acquire(
                selection,
                Some(&path),
                Instant::now() + Duration::from_secs(300),
            )
            .unwrap();
            assert_eq!(package.records.len(), identities(selection).unwrap().2);
        }
    }
}
