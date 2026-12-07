//! Bounded gitstore.seed/v1 payload reader and reviewed v0.1.0 trust anchors.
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
    pub expected_metadata: BTreeMap<String, Value>,
    pub notice_files: Vec<String>,
    pub notice_digests: BTreeMap<String, (u64, String)>,
    pub archive_digest: String,
    pub manifest_digest: Option<String>,
    pub selection: String,
    pub version: String,
    pub requirements: Value,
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

pub(crate) fn archive_format(archive: &Path, expected: &str, end: Instant) -> Result<String> {
    use std::io::{Seek, SeekFrom};
    let mut file = snapshot(archive, expected, end)?;
    let mut gzip_header = [0; 10];
    io(file.read_exact(&mut gzip_header))?;
    check(
        gzip_header == [31, 139, 8, 0, 0, 0, 0, 0, 2, 255],
        "noncanonical gzip header",
    )?;
    io(file.seek(SeekFrom::Start(0)))?;
    let mut decoder = flate2::bufread::GzDecoder::new(BufReader::new(file));
    let mut header = [0; 512];
    io(decoder.read_exact(&mut header))?;
    let length = octal(&header[124..136])?;
    check(
        length > 0 && length <= path_limit("bundle.json")?,
        "empty or oversized file",
    )?;
    check(
        header == tar_header("bundle.json", length)?,
        "missing or noncanonical package manifest",
    )?;
    let mut content = vec![0; length as usize];
    io(decoder.read_exact(&mut content))?;
    deadline(end)?;
    let text = std::str::from_utf8(&content).map_err(|_| invalid("invalid metadata JSON"))?;
    let value = input::bounded_json(text, 64 * 1024 * 1024)
        .map_err(|_| invalid("invalid metadata JSON"))?;
    value["package_format"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| invalid("missing package format"))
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
    if bundle["package_format"] != "gitstore.seed/v1" {
        return Err(Error::unsupported("gitstore.seed/v1 package format"));
    }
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
    let version = bundle["dataset"]["version"]
        .as_str()
        .filter(|v| {
            !v.is_empty()
                && v.len() <= 64
                && v.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_' | b'+'))
        })
        .ok_or_else(|| invalid("unsupported dataset version"))?
        .to_owned();
    check(
        bundle["dataset"]
            == json!({"name":"shopify-categories","version":version,"selection":selection,"metadata":"dataset.json"}),
        "dataset identity differs",
    )?;
    if bundle["requirements"]
        != json!({"capabilities":["repository-scoped-namespace-inference"],"resource_apis":[API]})
    {
        return Err(Error::unsupported(
            "supported seed target capabilities and resource APIs",
        ));
    }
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
        metadata["dataset_version"] == version && metadata["selection"] == selection,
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
            front["metadata"]["annotations"]
                .as_object()
                .is_some_and(|a| a.iter().all(|(k, v)| !k.is_empty() && v.is_string())),
            "invalid provenance annotations",
        )?;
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
        expected_metadata: BTreeMap::new(),
        notice_files: vec!["LICENSE".into(), "LICENSE-SHOPIFY".into()],
        notice_digests: BTreeMap::new(),
        archive_digest: format!("sha256:{expected}"),
        manifest_digest: None,
        selection: selection.into(),
        version,
        requirements: bundle["requirements"].clone(),
    })
}

const V2_FORMAT: &str = "gitstore.seed/v2";
const V2_CATEGORY_API: &str = "catalog.gitstore.dev/v1beta1";
pub(crate) const V2_RBAC_API: &str = "rbac.authorization.gitstore.dev/v1beta1";
const V2_CAPABILITY: &str = "repository-scoped-namespace-inference";
const V2_REPOSITORY: &str = "https://github.com/gitstore-dev/data";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct V2Resource {
    pub path: String,
    #[serde(rename = "apiVersion")]
    pub api_version: String,
    pub kind: String,
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
    pub depends_on: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct V2File {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

/// A content-verified v2 archive. This is intentionally separate from `Package`:
/// the v1 seed writer cannot safely submit v2 resources or RBAC grants.
pub struct V2Package {
    pub root: tempfile::TempDir,
    pub resources: Vec<V2Resource>,
    pub notices: Vec<V2File>,
    pub archive_digest: String,
    pub dataset: String,
    pub selection: String,
    pub version: String,
    pub requirements: Value,
}

fn v2_path_limit(path: &str) -> Result<u64> {
    check(
        path.is_ascii() && path.len() <= 100,
        "invalid v2 path length",
    )?;
    if matches!(
        path,
        "bundle.json" | "dataset.json" | "LICENSE" | "LICENSE-SHOPIFY"
    ) {
        return path_limit(path);
    }
    if path.starts_with("categories/") {
        return path_limit(path);
    }
    if let Some(rest) = path.strip_prefix("datasets/") {
        let parts: Vec<_> = rest.split('/').collect();
        let (file, directories) = parts
            .split_last()
            .ok_or_else(|| invalid("unsafe resource path"))?;
        check(
            !directories.is_empty()
                && directories
                    .iter()
                    .all(|component| valid_component(component))
                && file.ends_with(".yaml")
                && valid_component(file.trim_end_matches(".yaml")),
            "unsafe resource path",
        )?;
        return Ok(64 * 1024);
    }
    if let Some(rest) = path.strip_prefix("resources/") {
        let parts: Vec<_> = rest.split('/').collect();
        check(!parts.is_empty(), "unsafe resource path")?;
        let (file, directories) = parts.split_last().expect("at least one path component");
        check(
            directories
                .iter()
                .all(|component| valid_component(component)),
            "unsafe resource path",
        )?;
        let stem = file
            .strip_suffix(".md")
            .or_else(|| file.strip_suffix(".yaml"))
            .ok_or_else(|| invalid("unexpected resource extension"))?;
        check(valid_component(stem), "unsafe resource path")?;
        if file.ends_with(".md") {
            return Ok(1024 * 1024);
        }
        if file.ends_with(".yaml") {
            return Ok(64 * 1024);
        }
    }
    Err(invalid("unexpected v2 file"))
}

fn valid_component(component: &str) -> bool {
    !component.is_empty()
        && component
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn valid_name(name: &str) -> bool {
    name.len() <= 63
        && name.bytes().enumerate().all(|(index, byte)| {
            byte.is_ascii_lowercase()
                || byte.is_ascii_digit()
                || (byte == b'-' && index > 0 && index + 1 < name.len())
        })
        && name
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && name
            .bytes()
            .last()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
}

fn valid_group_identifier(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= 256 && !name.chars().any(char::is_control)
}

fn valid_version(version: &str) -> bool {
    let (release, suffix) = version
        .split_once('-')
        .map_or((version, None), |(release, suffix)| (release, Some(suffix)));
    let mut numbers = release.split('.');
    numbers.clone().count() == 3
        && numbers.all(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
        && suffix.is_none_or(|value| {
            !value.is_empty()
                && value
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
        })
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn canonical_json(value: &Value) -> Result<Vec<u8>> {
    let mut bytes =
        serde_json::to_vec_pretty(value).map_err(|_| invalid("invalid canonical JSON"))?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn v2_json(root: &Path, path: &str) -> Result<Value> {
    let bytes = io(fs::read(root.join(path)))?;
    check(
        bytes.len() <= 64 * 1024 * 1024,
        "metadata JSON exceeds limit",
    )?;
    let text = std::str::from_utf8(&bytes).map_err(|_| invalid("invalid metadata JSON"))?;
    let value = input::bounded_json(text, 64 * 1024 * 1024)
        .map_err(|_| invalid("invalid metadata JSON"))?;
    check(
        canonical_json(&value)? == bytes,
        "noncanonical metadata JSON",
    )?;
    Ok(value)
}

fn unpack_v2(
    archive: &Path,
    expected: &str,
    end: Instant,
) -> Result<(tempfile::TempDir, BTreeMap<String, Value>, u64)> {
    use std::io::{Seek, SeekFrom};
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
                    tar_bytes <= MAX_TAR && chunk[..n].iter().all(|byte| *byte == 0),
                    "invalid tar footer",
                )?;
            }
            check(
                tar_bytes.is_multiple_of(10240),
                "invalid tar record padding",
            )?;
            break;
        }
        let name_end = header[..100]
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(100);
        let path =
            std::str::from_utf8(&header[..name_end]).map_err(|_| invalid("invalid tar path"))?;
        let limit = v2_path_limit(path)?;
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
        check(pad.iter().all(|byte| *byte == 0), "nonzero tar padding")?;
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
            && order[1..].windows(2).all(|paths| paths[0] < paths[1]),
        "noncanonical tar ordering",
    )?;
    Ok((root, files, total))
}

/// Verify an approved archive digest and the complete data-only v2 envelope.
/// This performs content validation only; it does not discover or write to a target.
pub fn verify_v2(archive: &Path, expected: &str, end: Instant) -> Result<V2Package> {
    let (root, actual, expanded_bytes) = unpack_v2(archive, expected, end)?;
    check(
        actual.contains_key("bundle.json"),
        "missing package manifest",
    )?;
    let bundle = v2_json(root.path(), "bundle.json")?;
    check(
        bundle["package_format"] == V2_FORMAT,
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
    let dataset = &bundle["dataset"];
    keys(dataset, &["name", "version", "selection", "metadata"])?;
    let dataset_name = dataset["name"]
        .as_str()
        .filter(|name| valid_name(name))
        .ok_or_else(|| invalid("invalid dataset name"))?
        .to_owned();
    let selection = dataset["selection"]
        .as_str()
        .filter(|name| valid_name(name))
        .ok_or_else(|| invalid("invalid dataset selection"))?
        .to_owned();
    let version = dataset["version"]
        .as_str()
        .filter(|version| valid_version(version))
        .ok_or_else(|| invalid("invalid dataset version"))?
        .to_owned();
    check(
        dataset["metadata"] == "dataset.json",
        "invalid metadata path",
    )?;
    keys(&bundle["source"], &["repository", "commit"])?;
    check(
        bundle["source"]["repository"] == V2_REPOSITORY
            && bundle["source"]["commit"].as_str().is_some_and(|commit| {
                commit.len() == 40
                    && commit
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            }),
        "invalid source identity",
    )?;
    keys(&bundle["provenance"], &["lock_sha256"])?;
    check(
        bundle["provenance"]["lock_sha256"]
            .as_str()
            .is_some_and(valid_sha256),
        "invalid lock checksum",
    )?;

    let requirements = &bundle["requirements"];
    keys(
        requirements,
        &[
            "resource_apis",
            "capabilities",
            "scope",
            "namespace",
            "groups",
        ],
    )?;
    let resource_apis: Vec<String> = serde_json::from_value(requirements["resource_apis"].clone())
        .map_err(|_| invalid("invalid required APIs"))?;
    let mut supported_apis = vec![V2_CATEGORY_API.to_owned(), V2_RBAC_API.to_owned()];
    supported_apis.sort();
    let category_only = vec![V2_CATEGORY_API.to_owned()];
    let rbac_only = vec![V2_RBAC_API.to_owned()];
    check(
        resource_apis == category_only
            || resource_apis == rbac_only
            || resource_apis == supported_apis,
        "unsupported resource APIs",
    )?;
    let has_categories = resource_apis.iter().any(|api| api == V2_CATEGORY_API);
    check(
        requirements["capabilities"]
            == if has_categories {
                json!([V2_CAPABILITY])
            } else {
                json!([])
            }
            && requirements["scope"] == "repository"
            && requirements["namespace"] == "repository",
        "unsupported capabilities or resource scope",
    )?;
    let groups: Vec<String> = serde_json::from_value(requirements["groups"].clone())
        .map_err(|_| invalid("invalid required groups"))?;
    check(
        groups.iter().all(|group| valid_group_identifier(group))
            && groups.windows(2).all(|pair| pair[0] < pair[1]),
        "invalid or unsorted required groups",
    )?;

    let licenses: Vec<String> = serde_json::from_value(bundle["licenses"].clone())
        .map_err(|_| invalid("invalid license inventory"))?;
    check(
        licenses == ["LICENSE"] || licenses == ["LICENSE", "LICENSE-SHOPIFY"],
        "unsupported license notices",
    )?;
    for license in &licenses {
        check(actual.contains_key(license), "missing license notice")?;
        let text = io(fs::read_to_string(root.path().join(license)))?;
        check(
            text.contains("MIT")
                && text.contains("Permission is hereby granted")
                && text.bytes().all(|byte| {
                    byte.is_ascii()
                        && (byte == b'\n'
                            || byte == b'\r'
                            || byte == b'\t'
                            || (0x20..=0x7e).contains(&byte))
                }),
            "invalid MIT license notice",
        )?;
    }

    let file_count = bundle["file_count"]
        .as_u64()
        .ok_or_else(|| invalid("invalid file count"))?;
    let declared_expanded = bundle["expanded_bytes"]
        .as_u64()
        .ok_or_else(|| invalid("invalid expanded size"))?;
    check(
        file_count == actual.len() as u64
            && declared_expanded == expanded_bytes
            && expanded_bytes <= MAX_BYTES,
        "declared file count or expanded size differs",
    )?;
    let declared_files = bundle["files"]
        .as_array()
        .ok_or_else(|| invalid("missing file inventory"))?;
    let mut expected_files = Vec::with_capacity(actual.len().saturating_sub(1));
    for item in declared_files {
        keys(item, &["path", "bytes", "sha256"])?;
        let path = item["path"]
            .as_str()
            .ok_or_else(|| invalid("invalid file path"))?;
        check(
            path != "bundle.json",
            "bundle manifest cannot checksum itself",
        )?;
        let bytes = item["bytes"]
            .as_u64()
            .ok_or_else(|| invalid("invalid file size"))?;
        let digest = item["sha256"]
            .as_str()
            .filter(|value| valid_sha256(value))
            .ok_or_else(|| invalid("invalid file checksum"))?;
        let limit = v2_path_limit(path)?;
        check(bytes > 0 && bytes <= limit, "invalid file size")?;
        expected_files.push(json!({"path":path,"bytes":bytes,"sha256":digest}));
    }
    let actual_files: Vec<_> = actual
        .iter()
        .filter(|(path, _)| path.as_str() != "bundle.json")
        .map(|(_, item)| item.clone())
        .collect();
    check(
        expected_files == actual_files,
        "file inventory or checksum mismatch",
    )?;
    check(
        actual.contains_key("dataset.json")
            && licenses.iter().all(|license| actual.contains_key(license)),
        "metadata or license missing from inventory",
    )?;

    let metadata = v2_json(root.path(), "dataset.json")?;
    keys(
        &metadata,
        &[
            "format_version",
            "dataset_version",
            "selection",
            "inventory",
        ],
    )?;
    check(
        metadata["format_version"].as_u64() == Some(2)
            && metadata["dataset_version"] == version
            && metadata["selection"] == selection,
        "dataset identity mismatch",
    )?;
    let raw_records = metadata["inventory"]
        .as_array()
        .ok_or_else(|| invalid("invalid resource inventory"))?;
    check(
        !raw_records.is_empty() && raw_records.len() <= MAX_FILES,
        "invalid resource inventory",
    )?;
    let resources: Vec<V2Resource> = serde_json::from_value(Value::Array(raw_records.clone()))
        .map_err(|_| invalid("invalid resource inventory"))?;
    keys(
        &bundle["resources"],
        &["resources", "manifest_bytes", "inventory_sha256"],
    )?;
    let manifest_bytes = resources.iter().try_fold(0u64, |sum, resource| {
        sum.checked_add(resource.bytes)
            .ok_or_else(|| invalid("resource byte count overflow"))
    })?;
    check(
        bundle["resources"]["resources"].as_u64() == Some(resources.len() as u64)
            && bundle["resources"]["manifest_bytes"].as_u64() == Some(manifest_bytes)
            && bundle["resources"]["inventory_sha256"].as_str()
                == Some(hash(&canonical_json(&metadata["inventory"])?).as_str()),
        "resource inventory summary mismatch",
    )?;

    let mut identities = BTreeSet::new();
    let mut seen = BTreeMap::new();
    let mut found_groups = BTreeSet::new();
    let mut found_apis = BTreeSet::new();
    let resource_paths: BTreeSet<_> = resources
        .iter()
        .map(|resource| resource.path.as_str())
        .collect();
    check(
        resource_paths.len() == resources.len(),
        "duplicate resource path",
    )?;
    for resource in &resources {
        deadline(end)?;
        check(
            valid_name(&resource.name)
                && valid_sha256(&resource.sha256)
                && ((resource.api_version == V2_CATEGORY_API
                    && resource.kind == "CategoryTaxonomy")
                    || (resource.api_version == V2_RBAC_API
                        && matches!(resource.kind.as_str(), "Role" | "RoleBinding"))),
            "unsupported resource identity",
        )?;
        check(
            identities.insert((
                resource.api_version.clone(),
                resource.kind.clone(),
                resource.name.clone(),
            )),
            "duplicate resource identity",
        )?;
        let limit = v2_path_limit(&resource.path)?;
        check(
            resource.bytes > 0
                && resource.bytes <= limit
                && resource
                    .path
                    .ends_with(if resource.kind == "CategoryTaxonomy" {
                        ".md"
                    } else {
                        ".yaml"
                    }),
            "resource path or size mismatch",
        )?;
        let actual_record = actual
            .get(&resource.path)
            .ok_or_else(|| invalid("missing resource file"))?;
        check(
            actual_record["bytes"].as_u64() == Some(resource.bytes)
                && actual_record["sha256"].as_str() == Some(resource.sha256.as_str()),
            "resource file checksum mismatch",
        )?;
        let text = io(fs::read_to_string(root.path().join(&resource.path)))?;
        let document = if resource.kind == "CategoryTaxonomy" {
            let (frontmatter, body) = document(&text)?;
            validate_v2_category(&frontmatter, body, resource, &actual, &seen)?
        } else {
            let document: Value =
                serde_saphyr::from_str(&text).map_err(|_| invalid("invalid RBAC YAML"))?;
            validate_v2_rbac(&document, resource, &seen, &mut found_groups)?
        };
        check(
            document == resource.depends_on,
            "declared resource dependencies differ",
        )?;
        found_apis.insert(resource.api_version.clone());
        seen.insert(
            (
                resource.api_version.clone(),
                resource.kind.clone(),
                resource.name.clone(),
            ),
            resource.path.clone(),
        );
    }
    check(
        actual.keys().all(|path| {
            path == "bundle.json"
                || path == "dataset.json"
                || licenses.contains(path)
                || resource_paths.contains(path.as_str())
        }),
        "undeclared payload file",
    )?;
    check(
        found_apis.into_iter().collect::<Vec<_>>() == resource_apis
            && found_groups.into_iter().collect::<Vec<_>>() == groups,
        "requirements do not match resource profiles",
    )?;
    let notices = licenses
        .iter()
        .map(|path| {
            let file = &actual[path];
            Ok(V2File {
                path: path.clone(),
                bytes: file["bytes"]
                    .as_u64()
                    .ok_or_else(|| invalid("invalid license size"))?,
                sha256: file["sha256"]
                    .as_str()
                    .ok_or_else(|| invalid("invalid license checksum"))?
                    .to_owned(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(V2Package {
        root,
        resources,
        notices,
        archive_digest: format!("sha256:{expected}"),
        dataset: dataset_name,
        selection,
        version,
        requirements: requirements.clone(),
    })
}

fn validate_v2_category(
    frontmatter: &Value,
    body: &str,
    resource: &V2Resource,
    actual: &BTreeMap<String, Value>,
    seen: &BTreeMap<(String, String, String), String>,
) -> Result<Vec<String>> {
    keys(frontmatter, &["apiVersion", "kind", "metadata", "spec"])?;
    check(
        frontmatter["apiVersion"] == V2_CATEGORY_API && frontmatter["kind"] == "CategoryTaxonomy",
        "category API or kind mismatch",
    )?;
    let metadata = &frontmatter["metadata"];
    check(
        metadata.as_object().is_some_and(|object| {
            object
                .keys()
                .all(|key| matches!(key.as_str(), "name" | "labels" | "annotations"))
        }) && metadata["name"] == resource.name,
        "invalid category metadata",
    )?;
    for field in ["labels", "annotations"] {
        if let Some(values) = metadata.get(field) {
            check(
                values.as_object().is_some_and(|object| {
                    object.values().all(|value| {
                        value.as_str().is_some_and(|text| {
                            field == "annotations" || text.chars().count() <= 63
                        })
                    })
                }),
                "invalid category metadata values",
            )?;
        }
    }
    let spec = &frontmatter["spec"];
    check(
        spec.get("media").is_none(),
        "external category media is unsupported",
    )?;
    check(
        spec.as_object().is_some_and(|object| {
            object
                .keys()
                .all(|key| matches!(key.as_str(), "title" | "parentRef"))
        }),
        "invalid category spec",
    )?;
    check(
        spec["title"]
            .as_str()
            .is_some_and(|title| !title.is_empty() && title.chars().count() <= 200),
        "invalid category title",
    )?;
    let mut dependencies = Vec::new();
    if let Some(parent) = spec.get("parentRef") {
        check(
            parent.as_object().is_some_and(|object| {
                object
                    .keys()
                    .all(|key| matches!(key.as_str(), "apiVersion" | "kind" | "name"))
            }) && parent
                .get("apiVersion")
                .is_none_or(|api| api.as_str() == Some(V2_CATEGORY_API))
                && parent
                    .get("kind")
                    .is_none_or(|kind| kind.as_str() == Some("CategoryTaxonomy")),
            "unsupported category reference",
        )?;
        let parent_name = parent["name"]
            .as_str()
            .ok_or_else(|| invalid("invalid category parent"))?;
        let parent_path = seen
            .get(&(
                V2_CATEGORY_API.to_owned(),
                "CategoryTaxonomy".to_owned(),
                parent_name.to_owned(),
            ))
            .ok_or_else(|| invalid("missing or unordered category parent"))?;
        dependencies.push(parent_path.clone());
    }
    validate_category_links(body, &resource.path, actual)?;
    Ok(dependencies)
}

fn validate_category_links(body: &str, from: &str, actual: &BTreeMap<String, Value>) -> Result<()> {
    // Raw HTML and reference definitions are deliberately unsupported: without
    // a Markdown parser their media and destination semantics are ambiguous.
    check(!body.contains('<'), "unsupported category HTML")?;
    let bytes = body.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'[' {
            index += 1;
            continue;
        }
        let image = index > 0 && bytes[index - 1] == b'!';
        let start = index + 1;
        index = start;
        while index < bytes.len() && bytes[index] != b']' {
            check(
                !matches!(bytes[index], b'[' | b'\\'),
                "unsupported category link syntax",
            )?;
            index += 1;
        }
        check(index < bytes.len(), "unsupported category link syntax")?;
        index += 1;
        check(
            bytes.get(index) != Some(&b':'),
            "unsupported category reference definition",
        )?;
        if bytes.get(index) != Some(&b'(') {
            check(!image, "unsupported category image reference")?;
            continue;
        }
        index += 1;
        let target_start = index;
        while index < bytes.len() && bytes[index] != b')' {
            index += 1;
        }
        check(index < bytes.len(), "unsupported category link syntax")?;
        let destination = body[target_start..index].trim();
        index += 1;
        let (target, title) = destination
            .split_once(char::is_whitespace)
            .unwrap_or((destination, ""));
        let title = title.trim();
        check(
            !target.is_empty()
                && !target.contains(['\\', '(', '<', '>'])
                && (title.is_empty()
                    || (title.len() >= 2
                        && ((title.starts_with('"') && title.ends_with('"'))
                            || (title.starts_with('\'') && title.ends_with('\''))))),
            "unsupported category link syntax",
        )?;
        let scheme = target.split_once(':').is_some_and(|(scheme, _)| {
            !scheme.is_empty()
                && scheme.as_bytes()[0].is_ascii_alphabetic()
                && scheme
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
        });
        if scheme || target.starts_with("//") {
            check(!image, "external category media is unsupported")?;
            continue;
        }
        let path = target.split(['?', '#']).next().unwrap_or("");
        check(
            path.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'_' | b'-')
            }),
            "unsafe category link",
        )?;
        let resolved = if path.is_empty() {
            from.to_owned()
        } else {
            resolve_bundle_link(from, path).ok_or_else(|| invalid("unsafe category link"))?
        };
        check(actual.contains_key(&resolved), "broken local category link")?;
    }
    Ok(())
}

fn resolve_bundle_link(from: &str, target: &str) -> Option<String> {
    if target.starts_with('/') || target.contains('\\') {
        return None;
    }
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            value => parts.push(value),
        }
    }
    Some(parts.join("/"))
}

fn validate_v2_rbac(
    document: &Value,
    resource: &V2Resource,
    seen: &BTreeMap<(String, String, String), String>,
    groups: &mut BTreeSet<String>,
) -> Result<Vec<String>> {
    keys(document, &["apiVersion", "kind", "metadata", "spec"])?;
    check(
        document["apiVersion"] == V2_RBAC_API
            && document["kind"] == resource.kind
            && document["metadata"]["name"] == resource.name,
        "RBAC resource identity mismatch",
    )?;
    keys(&document["metadata"], &["name"])?;
    let spec = &document["spec"];
    if resource.kind == "Role" {
        keys(spec, &["rules"])?;
        let rules = spec["rules"]
            .as_array()
            .filter(|rules| !rules.is_empty() && rules.len() <= 100)
            .ok_or_else(|| invalid("invalid RBAC rules"))?;
        for rule in rules {
            keys(rule, &["resources", "verbs"])?;
            for (field, limit) in [("resources", 128), ("verbs", 32)] {
                let values = rule[field]
                    .as_array()
                    .filter(|values| !values.is_empty() && values.len() <= limit)
                    .ok_or_else(|| invalid("invalid RBAC rule"))?;
                check(
                    values.iter().all(|value| {
                        value
                            .as_str()
                            .is_some_and(|text| text.len() <= 256 && valid_rbac_value(field, text))
                    }),
                    "invalid RBAC rule",
                )?;
            }
        }
        Ok(Vec::new())
    } else {
        keys(spec, &["roleRef", "subjects"])?;
        keys(&spec["roleRef"], &["kind", "name"])?;
        check(
            spec["roleRef"]["kind"] == "Role",
            "unsupported RBAC role reference",
        )?;
        let role_name = spec["roleRef"]["name"]
            .as_str()
            .filter(|name| valid_name(name))
            .ok_or_else(|| invalid("invalid RBAC role reference"))?;
        let role_path = seen
            .get(&(
                V2_RBAC_API.to_owned(),
                "Role".to_owned(),
                role_name.to_owned(),
            ))
            .ok_or_else(|| invalid("missing or unordered RBAC role"))?;
        let subjects = spec["subjects"]
            .as_array()
            .filter(|subjects| !subjects.is_empty() && subjects.len() <= 1000)
            .ok_or_else(|| invalid("invalid RBAC subjects"))?;
        for subject in subjects {
            keys(subject, &["kind", "name"])?;
            let name = subject["name"]
                .as_str()
                .filter(|name| valid_group_identifier(name))
                .ok_or_else(|| invalid("invalid RBAC group"))?;
            check(subject["kind"] == "Group", "unsupported RBAC subject")?;
            groups.insert(name.to_owned());
        }
        Ok(vec![role_path.clone()])
    }
}

fn valid_rbac_value(field: &str, value: &str) -> bool {
    if value == "*" {
        return true;
    }
    if field == "verbs" {
        return value
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase())
            && value
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'-');
    }
    let mut parts = value.split('/');
    let resource = parts.next().unwrap_or("");
    let subresource = parts.next();
    parts.next().is_none()
        && !resource.is_empty()
        && resource
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic())
        && resource.bytes().all(|byte| byte.is_ascii_alphanumeric())
        && subresource.is_none_or(|part| {
            part.bytes()
                .next()
                .is_some_and(|byte| byte.is_ascii_lowercase())
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'-')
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
            expected_metadata: BTreeMap::new(),
            notice_files: vec!["LICENSE".into(), "LICENSE-SHOPIFY".into()],
            notice_digests: BTreeMap::new(),
            archive_digest: format!("sha256:{}", "a".repeat(64)),
            manifest_digest: Some(format!("sha256:{}", "b".repeat(64))),
            selection: "starter".into(),
            version: "0.1.0".into(),
            requirements: json!({"capabilities":["repository-scoped-namespace-inference"],"resource_apis":[API]}),
        }
    }
    fn encoded(value: &Value) -> Vec<u8> {
        format!("{}\n", serde_json::to_string_pretty(value).unwrap()).into_bytes()
    }
    pub(crate) fn archive(files: BTreeMap<String, Vec<u8>>) -> Vec<u8> {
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
    pub(crate) fn files() -> BTreeMap<String, Vec<u8>> {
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
            "source":{"repository":"https://github.com/gitstore-dev/data","commit":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},"provenance":{},"requirements":{"capabilities":["repository-scoped-namespace-inference"],"resource_apis":[API]},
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
    fn v2_files() -> BTreeMap<String, Vec<u8>> {
        let mut files = BTreeMap::from([
            (
                "LICENSE".into(),
                b"MIT License\nPermission is hereby granted\n".to_vec(),
            ),
            (
                "resources/catalog/root.md".into(),
                b"---\napiVersion: catalog.gitstore.dev/v1beta1\nkind: CategoryTaxonomy\nmetadata:\n  name: root\nspec:\n  title: Root\n---\nRoot\n".to_vec(),
            ),
            (
                "resources/catalog/child.md".into(),
                b"---\napiVersion: catalog.gitstore.dev/v1beta1\nkind: CategoryTaxonomy\nmetadata:\n  name: child\nspec:\n  title: Child\n  parentRef:\n    name: root\n---\nChild\n".to_vec(),
            ),
            (
                "resources/access/role.yaml".into(),
                b"apiVersion: rbac.authorization.gitstore.dev/v1beta1\nkind: Role\nmetadata:\n  name: reader\nspec:\n  rules:\n    - resources: [repository/contents]\n      verbs: [read]\n".to_vec(),
            ),
            (
                "resources/access/binding.yaml".into(),
                b"apiVersion: rbac.authorization.gitstore.dev/v1beta1\nkind: RoleBinding\nmetadata:\n  name: binding\nspec:\n  roleRef:\n    kind: Role\n    name: reader\n  subjects:\n    - kind: Group\n      name: staff\n".to_vec(),
            ),
        ]);
        let inventory = [
            (
                "resources/catalog/root.md",
                V2_CATEGORY_API,
                "CategoryTaxonomy",
                "root",
                vec![],
            ),
            (
                "resources/catalog/child.md",
                V2_CATEGORY_API,
                "CategoryTaxonomy",
                "child",
                vec!["resources/catalog/root.md"],
            ),
            (
                "resources/access/role.yaml",
                V2_RBAC_API,
                "Role",
                "reader",
                vec![],
            ),
            (
                "resources/access/binding.yaml",
                V2_RBAC_API,
                "RoleBinding",
                "binding",
                vec!["resources/access/role.yaml"],
            ),
        ];
        let records: Vec<_> = inventory
            .iter()
            .map(|(path, api, kind, name, depends_on)| {
                let bytes = &files[*path];
                json!({"path":path,"apiVersion":api,"kind":kind,"name":name,
                    "bytes":bytes.len(),"sha256":hash(bytes),"depends_on":depends_on})
            })
            .collect();
        let metadata = json!({
            "format_version":2,
            "dataset_version":"1.2.3",
            "selection":"example",
            "inventory":records
        });
        files.insert("dataset.json".into(), encoded(&metadata));
        let api_list = vec![V2_CATEGORY_API, V2_RBAC_API];
        let files_inventory: Vec<_> = files
            .iter()
            .map(|(path, bytes)| json!({"path":path,"bytes":bytes.len(),"sha256":hash(bytes)}))
            .collect();
        let mut bundle = json!({
            "package_format":V2_FORMAT,
            "dataset":{"name":"another-dataset","version":"1.2.3","selection":"example","metadata":"dataset.json"},
            "source":{"repository":V2_REPOSITORY,"commit":"a".repeat(40)},
            "requirements":{
                "resource_apis":api_list,
                "capabilities":[V2_CAPABILITY],
                "scope":"repository",
                "namespace":"repository",
                "groups":["staff"]
            },
            "resources":{
                "resources":records.len(),
                "manifest_bytes":records.iter().map(|record| record["bytes"].as_u64().unwrap()).sum::<u64>(),
                "inventory_sha256":hash(&encoded(&Value::Array(records)))
            },
            "provenance":{"lock_sha256":"b".repeat(64)},
            "licenses":["LICENSE"],
            "files":files_inventory,
            "file_count":files.len()+1,
            "expanded_bytes":0
        });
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
    fn v2_group_files(
        required_groups: &[&str],
        subject_groups: &[&str],
    ) -> BTreeMap<String, Vec<u8>> {
        let mut files = v2_files();
        let mut bundle: Value = serde_json::from_slice(&files["bundle.json"]).unwrap();
        bundle["requirements"]["groups"] = json!(required_groups);
        files.insert("bundle.json".into(), encoded(&bundle));
        let subjects = subject_groups
            .iter()
            .map(|group| {
                format!(
                    "    - kind: Group\n      name: {}\n",
                    serde_json::to_string(group).unwrap()
                )
            })
            .collect::<String>();
        files.insert(
            "resources/access/binding.yaml".into(),
            format!(
                concat!(
                    "apiVersion: rbac.authorization.gitstore.dev/v1beta1\n",
                    "kind: RoleBinding\n",
                    "metadata:\n",
                    "  name: binding\n",
                    "spec:\n",
                    "  roleRef:\n",
                    "    kind: Role\n",
                    "    name: reader\n",
                    "  subjects:\n",
                    "{subjects}"
                ),
                subjects = subjects
            )
            .into_bytes(),
        );
        refresh_v2(&mut files);
        files
    }
    fn refresh_v2(files: &mut BTreeMap<String, Vec<u8>>) {
        let mut metadata: Value = serde_json::from_slice(&files["dataset.json"]).unwrap();
        for record in metadata["inventory"].as_array_mut().unwrap() {
            let path = record["path"].as_str().unwrap();
            let bytes = &files[path];
            record["bytes"] = json!(bytes.len());
            record["sha256"] = json!(hash(bytes));
        }
        files.insert("dataset.json".into(), encoded(&metadata));
        let records = metadata["inventory"].as_array().unwrap().clone();
        let mut bundle: Value = serde_json::from_slice(&files["bundle.json"]).unwrap();
        bundle["resources"]["resources"] = json!(records.len());
        bundle["resources"]["manifest_bytes"] = json!(
            records
                .iter()
                .map(|record| record["bytes"].as_u64().unwrap())
                .sum::<u64>()
        );
        bundle["resources"]["inventory_sha256"] = json!(hash(&encoded(&Value::Array(records))));
        bundle["files"] =
            json!(files
            .iter()
            .filter(|(path, _)| path.as_str() != "bundle.json")
            .map(|(path, bytes)| json!({"path":path,"bytes":bytes.len(),"sha256":hash(bytes)}))
            .collect::<Vec<_>>());
        bundle["file_count"] = json!(files.len());
        let rest: usize = files
            .iter()
            .filter(|(path, _)| path.as_str() != "bundle.json")
            .map(|(_, bytes)| bytes.len())
            .sum();
        loop {
            let total = rest + encoded(&bundle).len();
            if bundle["expanded_bytes"] == total {
                break;
            }
            bundle["expanded_bytes"] = json!(total);
        }
        files.insert("bundle.json".into(), encoded(&bundle));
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
    fn verify_v2_bytes(data: &[u8]) -> Result<V2Package> {
        let temp = tempfile::NamedTempFile::new().unwrap();
        fs::write(temp.path(), data).unwrap();
        verify_v2(
            temp.path(),
            &hash(data),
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
    fn verifies_v2_mixed_profiles_in_inventory_order_without_changing_v1_behavior() {
        let files = v2_files();
        let archive = archive(files);
        let package = verify_v2_bytes(&archive).unwrap();
        assert_eq!(package.dataset, "another-dataset");
        assert_eq!(package.selection, "example");
        assert_eq!(package.resources.len(), 4);
        assert_eq!(
            package.resources[1].depends_on,
            ["resources/catalog/root.md"]
        );
        assert_eq!(package.requirements["groups"], json!(["staff"]));
        assert!(verify_bytes(&archive).is_err());
    }
    #[test]
    fn v2_dry_run_dispatch_builds_local_plan_without_target_requests_or_receipt() {
        use crate::config::{Account, Context, Effective};
        use clap::Parser;

        let archive_bytes = archive(v2_files());
        let root = tempfile::tempdir().unwrap();
        let archive_path = root.path().join("seed.tar.gz");
        fs::write(&archive_path, &archive_bytes).unwrap();
        let archive_digest = format!("sha256:{}", hash(&archive_bytes));
        let credential_path = root.path().join("synthetic-token");
        fs::write(&credential_path, "synthetic-only-token").unwrap();
        let state_dir = root.path().join("state");
        let cli = crate::cli::Cli::parse_from([
            "gs",
            "--credential-file",
            credential_path.to_str().unwrap(),
            "seed",
            "--archive",
            archive_path.to_str().unwrap(),
            "--expected-archive-digest",
            &archive_digest,
            "--dry-run",
            "--state-dir",
            state_dir.to_str().unwrap(),
            "-o",
            "json",
        ]);
        assert!(cli.preflight().is_ok());
        let crate::cli::Command::Seed(args) = &cli.command else {
            panic!()
        };
        let effective = Effective {
            name: "test".into(),
            context: Context {
                endpoint: "http://127.0.0.1:1/graphql".into(),
                account: "alice".into(),
                contract_profile: None,
                namespace: None,
                repository: None,
                git_ref: None,
                git_endpoint: None,
                git_auth: None,
                allow_loopback_http: false,
                accounts: BTreeMap::from([(
                    "alice".into(),
                    Account {
                        issuer: "test".into(),
                        credential_source: "file".into(),
                        auth: None,
                    },
                )]),
            },
            sources: BTreeMap::new(),
        };

        let preview = crate::seed::dispatch(&cli, &effective, args).unwrap();
        assert_eq!(preview["resources"], 4);
        assert_eq!(preview["submission"], "not-submitted");
        assert_eq!(preview["previewCompleteness"], "partial-local-only");
        assert_eq!(preview["importSafety"], "not-established");
        assert_eq!(preview["targetComparison"], "not-performed");
        assert_eq!(preview["targetIdentity"], "not-checked");
        assert_eq!(preview["authorization"], "not-reviewed");
        assert_eq!(preview["conflicts"], "not-checked");
        assert_eq!(preview["deploymentQualification"], "not-checked");
        assert_eq!(preview["groupMembership"], "not-inferred");
        assert_eq!(preview["batches"][0]["end"], 1);
        assert_eq!(preview["batches"][1]["start"], 1);
        assert_eq!(preview["batches"][1]["end"], 3);
        assert_eq!(preview["batches"][2]["start"], 3);
        assert_eq!(preview["batches"][2]["end"], 4);
        assert!(!state_dir.exists());
    }
    #[test]
    fn accepts_bounded_case_sensitive_authorization_group_identifiers() {
        let max_len = "x".repeat(256);
        let groups = [
            "Tenant:Case-Sensitive",
            "system:group:demo-readers",
            max_len.as_str(),
        ];
        let bytes = archive(v2_group_files(&groups, &groups));
        let package = verify_v2_bytes(&bytes).unwrap();
        assert_eq!(package.requirements["groups"], json!(groups));

        let too_long = "x".repeat(257);
        for invalid in [
            "",
            "   ",
            "\u{2003}",
            "name\nwith-control",
            too_long.as_str(),
        ] {
            let invalid_requirements = archive(v2_group_files(&[invalid], &["valid"]));
            let error = verify_v2_bytes(&invalid_requirements).err().unwrap();
            assert!(
                error
                    .message
                    .contains("invalid or unsorted required groups")
            );

            let invalid_subject = archive(v2_group_files(&["valid"], &[invalid]));
            let error = verify_v2_bytes(&invalid_subject).err().unwrap();
            assert!(error.message.contains("invalid RBAC group"));
        }
    }
    #[test]
    fn rejects_v2_unknown_profiles_bad_dependencies_and_unsafe_paths() {
        let mut files = v2_files();
        let mut metadata: Value = serde_json::from_slice(&files["dataset.json"]).unwrap();
        metadata["inventory"][2]["kind"] = json!("User");
        files.insert("dataset.json".into(), encoded(&metadata));
        refresh_v2(&mut files);
        assert!(verify_v2_bytes(&archive(files)).is_err());

        let mut files = v2_files();
        let mut metadata: Value = serde_json::from_slice(&files["dataset.json"]).unwrap();
        metadata["inventory"][1]["depends_on"] = json!([]);
        files.insert("dataset.json".into(), encoded(&metadata));
        refresh_v2(&mut files);
        assert!(verify_v2_bytes(&archive(files)).is_err());

        let mut files = v2_files();
        files.insert("../outside".into(), b"payload".to_vec());
        assert!(verify_v2_bytes(&archive(files)).is_err());
    }
    #[test]
    fn accepts_v2_resources_without_optional_path_components() {
        assert!(v2_path_limit("datasets/another-dataset/access/reader.yaml").is_ok());
        assert!(v2_path_limit("datasets/../outside/reader.yaml").is_err());
        let mut files = v2_files();
        let path_map = [
            ("resources/catalog/root.md", "resources/root.md"),
            ("resources/catalog/child.md", "resources/child.md"),
            ("resources/access/role.yaml", "resources/role.yaml"),
            ("resources/access/binding.yaml", "resources/binding.yaml"),
        ];
        for (old, new) in path_map {
            let contents = files.remove(old).unwrap();
            files.insert(new.into(), contents);
        }
        let mut metadata: Value = serde_json::from_slice(&files["dataset.json"]).unwrap();
        for resource in metadata["inventory"].as_array_mut().unwrap() {
            for (old, new) in path_map {
                if resource["path"] == old {
                    resource["path"] = json!(new);
                }
                for dependency in resource["depends_on"].as_array_mut().unwrap() {
                    if dependency == old {
                        *dependency = json!(new);
                    }
                }
            }
        }
        files.insert("dataset.json".into(), encoded(&metadata));
        refresh_v2(&mut files);

        assert_eq!(verify_v2_bytes(&archive(files)).unwrap().resources.len(), 4);
    }
    #[test]
    fn rejects_category_external_media_references() {
        let mut files = v2_files();
        let root = files.get_mut("resources/catalog/root.md").unwrap();
        let text = std::str::from_utf8(root).unwrap();
        *root = text
            .replace(
                "spec:\n  title: Root\n",
                "spec:\n  title: Root\n  media:\n    - fileRef:\n        kind: File\n        name: banner\n",
            )
            .into_bytes();
        refresh_v2(&mut files);
        assert!(verify_v2_bytes(&archive(files)).is_err());

        let mut files = v2_files();
        let root = files.get_mut("resources/catalog/root.md").unwrap();
        let text = std::str::from_utf8(root).unwrap();
        *root = text
            .replace(
                "---\nRoot\n",
                "---\n![remote](https://example.test/banner.png)\n",
            )
            .into_bytes();
        refresh_v2(&mut files);
        assert!(verify_v2_bytes(&archive(files)).is_err());
    }
    #[test]
    fn validates_v2_category_markdown_links() {
        let mut files = v2_files();
        let root = files.get_mut("resources/catalog/root.md").unwrap();
        let text = std::str::from_utf8(root).unwrap();
        *root = text
            .replace(
                "---\nRoot\n",
                "---\n[child](child.md) [license](../../LICENSE \"License\") [section](#heading) [web](https://example.test/) ![local image](child.md)\n",
            )
            .into_bytes();
        refresh_v2(&mut files);
        assert!(verify_v2_bytes(&archive(files)).is_ok());

        for body in [
            "[missing](missing.md)",
            "[escape](../../../LICENSE)",
            "[encoded](%2e%2e/child.md)",
            "![local](missing.md)",
        ] {
            let mut files = v2_files();
            let root = files.get_mut("resources/catalog/root.md").unwrap();
            let text = std::str::from_utf8(root).unwrap();
            *root = text
                .replace("---\nRoot\n", &format!("---\n{body}\n"))
                .into_bytes();
            refresh_v2(&mut files);
            assert!(verify_v2_bytes(&archive(files)).is_err(), "{body}");
        }
    }

    #[test]
    fn rejects_v2_ambiguous_or_external_markdown_media() {
        for body in [
            "![banner](https://example.test/banner.png)",
            "![](//example.test/banner.png)",
            "![banner](data:image/png;base64,abc)",
            "![banner][remote]\n\n[remote]: https://example.test/banner.png",
            "![banner][]\n\n[banner]: https://example.test/banner.png",
            "![banner]\n\n[banner]: https://example.test/banner.png",
            "<img src=\"https://example.test/banner.png\">",
            "<video><source src=\"https://example.test/movie.mp4\"></video>",
            "![nested [alt]](https://example.test/banner.png)",
            "![banner](https\\://example.test/banner.png)",
            "[link][missing]\n\n[missing]: missing.md",
        ] {
            let mut files = v2_files();
            let root = files.get_mut("resources/catalog/root.md").unwrap();
            let text = std::str::from_utf8(root).unwrap();
            *root = text
                .replace("---\nRoot\n", &format!("---\n{body}\n"))
                .into_bytes();
            refresh_v2(&mut files);
            assert!(verify_v2_bytes(&archive(files)).is_err(), "{body}");
        }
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
    #[ignore = "Requires downloaded published v0.2.0 archives; set GITSTORE_SEED_V2_ARCHIVES"]
    fn published_v020_archives_validate() {
        let directory = std::env::var("GITSTORE_SEED_V2_ARCHIVES").unwrap();
        for (file, digest, dataset, selection, count) in [
            (
                "gitstore-categories-0.2.0-starter.tar.gz",
                "fe38f3b74f568421520e26d434f39023bef82946e09c93097fafdbb78371427a",
                "shopify-categories",
                "starter",
                266,
            ),
            (
                "gitstore-categories-0.2.0-full.tar.gz",
                "df74b4dd23e3a0a5d1ce9154c94bc31118d00472f253c1ca5b00d8db9dc75e78",
                "shopify-categories",
                "full",
                64_292,
            ),
            (
                "gitstore-rbac-0.2.0-demo.tar.gz",
                "dd4e3da88d95b32a22b079cea6e57a7743a7bd789c51879c3e2ea41e1060a94a",
                "demo-rbac",
                "demo",
                2,
            ),
        ] {
            let package = verify_v2(
                &Path::new(&directory).join(file),
                digest,
                Instant::now() + Duration::from_secs(300),
            )
            .unwrap();
            assert_eq!(package.dataset, dataset);
            assert_eq!(package.selection, selection);
            assert_eq!(package.resources.len(), count);
        }
    }
    #[test]
    #[ignore = "Requires downloaded published v0.1.0 archives; set GITSTORE_SEED_ARCHIVES"]
    fn published_v010_starter_and_full_are_compatible() {
        let directory = std::env::var("GITSTORE_SEED_ARCHIVES").unwrap();
        for selection in ["starter", "full"] {
            let path =
                Path::new(&directory).join(format!("gitstore-categories-0.1.0-{selection}.tar.gz"));
            let package = verify(
                &path,
                identities(selection).unwrap().0,
                selection,
                Instant::now() + Duration::from_secs(300),
            )
            .unwrap();
            assert_eq!(package.records.len(), identities(selection).unwrap().2);
        }
    }
}
