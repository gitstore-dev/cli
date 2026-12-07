//! Resumable v1 submission and read-only v2 planning.
use crate::{
    cli::{Cli, SeedArgs},
    config::{self, Effective},
    credentials,
    error::{Error, Result},
    git, graphql, input,
    seed_bundle::{self as bundle, Package, check, deadline},
};
use fs2::FileExt;
use git2::{IndexEntry, IndexTime, Oid, Repository, Signature, Time};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

fn local<T>(result: std::io::Result<T>) -> Result<T> {
    result.map_err(|_| Error::usage("Cannot access private seed state"))
}
fn g<T>(result: std::result::Result<T, git2::Error>) -> Result<T> {
    result.map_err(|_| Error::remote("Seed Git object operation failed"))
}
fn conflict(message: &str) -> Error {
    Error::new(5, "CONFLICT", message)
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    pub start: usize,
    pub end: usize,
    pub bytes: u64,
}
pub fn batches(package: &Package, count: usize, bytes: u64) -> Result<Vec<Batch>> {
    let mut result = Vec::new();
    let mut start = 0;
    let mut length = ["LICENSE", "LICENSE-SHOPIFY"]
        .iter()
        .try_fold(0u64, |total, path| {
            Ok::<_, Error>(total + local(fs::metadata(package.root.path().join(path)))?.len())
        })?;
    let mut in_batch = BTreeSet::new();
    for (i, record) in package.records.iter().enumerate() {
        check(record.bytes <= bytes, "one category exceeds batch bound")?;
        if i > start
            && (i - start >= count
                || length + record.bytes > bytes
                || record.parent.as_ref().is_some_and(|p| in_batch.contains(p)))
        {
            result.push(Batch {
                start,
                end: i,
                bytes: length,
            });
            start = i;
            length = 0;
            in_batch.clear();
        }
        in_batch.insert(record.name.clone());
        length += record.bytes;
        check(
            length <= bytes,
            "batch including notices exceeds byte bound",
        )?;
    }
    result.push(Batch {
        start,
        end: package.records.len(),
        bytes: length,
    });
    Ok(result)
}
fn v2_batches(package: &bundle::V2Package, count: usize, bytes: u64) -> Result<Vec<Batch>> {
    check(
        count > 0 && bytes > 0 && !package.resources.is_empty(),
        "invalid v2 batch limits or empty resource plan",
    )?;
    let mut result = Vec::new();
    let mut start = 0;
    let mut length = 0u64;
    let mut in_batch = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for (i, resource) in package.resources.iter().enumerate() {
        check(
            resource
                .depends_on
                .iter()
                .all(|dependency| seen.contains(dependency)),
            "v2 resource dependency is missing or unordered",
        )?;
        check(
            seen.insert(resource.path.clone()),
            "duplicate v2 resource path",
        )?;
        check(
            resource.bytes <= bytes,
            "one v2 resource exceeds batch bound",
        )?;
        let next_length = length
            .checked_add(resource.bytes)
            .ok_or_else(|| Error::usage("V2 batch byte count overflow"))?;
        let dependency_in_batch = resource
            .depends_on
            .iter()
            .any(|dependency| in_batch.contains(dependency));
        if i > start && (i - start >= count || next_length > bytes || dependency_in_batch) {
            result.push(Batch {
                start,
                end: i,
                bytes: length,
            });
            start = i;
            length = 0;
            in_batch.clear();
        }
        length = length
            .checked_add(resource.bytes)
            .ok_or_else(|| Error::usage("V2 batch byte count overflow"))?;
        check(length <= bytes, "v2 batch exceeds byte bound")?;
        in_batch.insert(resource.path.clone());
    }
    result.push(Batch {
        start,
        end: package.resources.len(),
        bytes: length,
    });
    Ok(result)
}

fn v2_preview(
    package: &bundle::V2Package,
    manifest_digest: Option<&str>,
    count: usize,
    bytes: u64,
    format: crate::cli::Format,
) -> Result<Value> {
    let batches = v2_batches(package, count, bytes)?;
    let detailed = matches!(format, crate::cli::Format::Json | crate::cli::Format::Yaml);
    let mut resources = Vec::with_capacity(if detailed { package.resources.len() } else { 0 });
    for resource in &package.resources {
        let path = package.root.path().join(&resource.path);
        let metadata = fs::symlink_metadata(&path)
            .map_err(|_| Error::usage("Verified v2 resource is unavailable"))?;
        check(
            metadata.is_file()
                && !metadata.file_type().is_symlink()
                && metadata.len() == resource.bytes,
            "verified v2 resource changed during preview",
        )?;
        let content =
            fs::read(&path).map_err(|_| Error::usage("Verified v2 resource is unavailable"))?;
        check(
            content.len() as u64 == resource.bytes && bundle::hash(&content) == resource.sha256,
            "verified v2 resource changed during preview",
        )?;
        if detailed {
            resources.push(json!({
                "path":resource.path,
                "apiVersion":resource.api_version,
                "kind":resource.kind,
                "name":resource.name,
                "bytes":resource.bytes,
                "sha256":resource.sha256,
                "dependsOn":resource.depends_on,
            }));
        }
    }
    let mut preview = json!({
        "format":"gitstore.seed/v2",
        "dataset":package.dataset,
        "datasetVersion":package.version,
        "selection":package.selection,
        "archiveDigest":package.archive_digest,
        "manifestDigest":manifest_digest,
        "requirements":package.requirements,
        "resources":package.resources.len(),
        "planOnly":true,
        "targetComparison":"not-performed",
        "targetCapability":"not-verified",
        "identityBinding":"not-verified",
        "permissionReview":"not-performed",
        "groupMembership":"not-inferred",
        "submission":"not-submitted",
        "materialization":"unobserved",
        "admission":"unverified",
        "readiness":"unverified",
        "dryRun":true,
    });
    if detailed {
        preview["resourcePlan"] = json!(resources);
        preview["batches"] = json!(batches);
        let serialized_len = match format {
            crate::cli::Format::Json => serde_json::to_vec_pretty(&preview)
                .map_err(|_| Error::usage("Cannot encode v2 preview"))?
                .len(),
            crate::cli::Format::Yaml => serde_saphyr::to_string(&preview)
                .map_err(|_| Error::usage("Cannot encode v2 preview"))?
                .len(),
            _ => unreachable!("only JSON and YAML request detailed plans"),
        };
        if serialized_len.saturating_add(1024) > 16 * 1024 * 1024 {
            return Err(Error::usage(
                "V2 preview exceeds 16 MiB; use table output for a summary",
            ));
        }
    } else {
        preview["batchCount"] = json!(batches.len());
        preview["batchSize"] = json!(count);
        preview["batchBytes"] = json!(bytes);
        preview["planDetails"] = json!("Use -o json or -o yaml for resource and batch details");
    }
    Ok(preview)
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    version: u32,
    scope: Value,
    base: Option<String>,
    timestamp: i64,
    batches: Vec<Batch>,
    commits: Vec<String>,
    submitted: usize,
    uids: BTreeMap<String, String>,
}
fn receipt_exists(directory: &Path) -> Result<bool> {
    match fs::symlink_metadata(directory.join("receipt.json")) {
        Ok(metadata) => {
            check(
                metadata.is_file() && !metadata.file_type().is_symlink() && metadata.nlink() == 1,
                "receipt must be an ordinary single-link file",
            )?;
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            for entry in local(fs::read_dir(directory))? {
                if local(entry)?.file_name() != "lock" {
                    return Err(conflict(
                        "State directory has files without a seed receipt; preserve it and select a fresh empty directory",
                    ));
                }
            }
            Ok(false)
        }
        Err(_) => Err(Error::usage("Cannot inspect seed receipt")),
    }
}
fn save(directory: &Path, receipt: &Receipt) -> Result<()> {
    let mut file = local(tempfile::NamedTempFile::new_in(directory))?;
    local(
        file.write_all(
            &serde_json::to_vec_pretty(receipt)
                .map_err(|_| Error::usage("Cannot encode seed receipt"))?,
        ),
    )?;
    local(file.as_file().sync_all())?;
    file.persist(directory.join("receipt.json"))
        .map_err(|_| Error::usage("Cannot persist seed receipt"))?;
    local(File::open(directory))?
        .sync_all()
        .map_err(|_| Error::usage("Cannot sync seed state"))
}
pub(crate) fn lock(directory: &Path) -> Result<File> {
    crate::daemon_start::directory(directory).map_err(|_| {
        Error::usage("Seed state directory must be absolute, private, owned and free of symlinks")
    })?;
    let file = local(
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(directory.join("lock")),
    )?;
    let metadata = local(file.metadata())?;
    check(
        metadata.is_file()
            && metadata.nlink() == 1
            && metadata.uid() == unsafe { libc::geteuid() }
            && metadata.mode() & 0o777 == 0o600,
        "unsafe seed lock file",
    )?;
    file.try_lock_exclusive()
        .map_err(|_| conflict("Another seed process owns this state directory"))?;
    Ok(file)
}
fn query(client: &graphql::Client, query: String, variables: Value) -> Result<Value> {
    let reply = client.execute(&graphql::validate(
        json!({"query":query,"variables":variables}),
    )?)?;
    if let Some(error) = reply.error {
        return Err(error);
    }
    reply
        .body
        .get("data")
        .filter(|v| v.is_object())
        .cloned()
        .ok_or_else(|| Error::remote("Seed preflight returned no data"))
}
fn namespace_names(
    client: &graphql::Client,
    namespace: &str,
    end: Instant,
) -> Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    let mut after = Value::Null;
    let mut cursors = BTreeSet::new();
    for _ in 0..=700 {
        deadline(end)?;
        let value = query(client, "query SeedNames($namespace:String!,$after:String){categories(namespace:$namespace,first:100,after:$after){edges{node{metadata{name}}} pageInfo{hasNextPage endCursor}}}".into(), json!({"namespace":namespace,"after":after}))?;
        let connection = &value["categories"];
        let edges = connection["edges"]
            .as_array()
            .ok_or_else(|| Error::remote("Missing category connection"))?;
        check(edges.len() <= 100, "category page exceeds its bound")?;
        for edge in edges {
            let name = edge["node"]["metadata"]["name"]
                .as_str()
                .ok_or_else(|| Error::remote("Missing category name"))?;
            check(
                name.len() <= 253 && names.len() < 70_000,
                "category name/count exceeds seed bounds",
            )?;
            if !names.insert(name.into()) {
                return Err(conflict(
                    "Category listing changed; retry with a stable target",
                ));
            }
        }
        if connection["pageInfo"]["hasNextPage"] == false {
            return Ok(names);
        }
        let cursor = connection["pageInfo"]["endCursor"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::remote("Missing category page cursor"))?;
        check(
            cursors.insert(cursor.to_owned()),
            "repeated category cursor",
        )?;
        after = json!(cursor);
    }
    Err(Error::unsupported(
        "Seed namespace listing exceeds 70,000 category bound",
    ))
}
/// Observe only this batch: public desired state is evidence, not a terminal report.
fn observation_data(reply: graphql::Reply, count: usize) -> Result<Value> {
    let pending = reply.body["errors"].as_array().is_some_and(|errors| {
        !errors.is_empty()
            && errors.iter().all(|error| {
                let path = error["path"].as_array();
                error["extensions"]["code"] == "NOT_FOUND"
                    && path.is_some_and(|path| {
                        path.len() == 1
                            && path[0].as_str().is_some_and(|alias| {
                                alias
                                    .strip_prefix('r')
                                    .and_then(|n| n.parse::<usize>().ok())
                                    .is_some_and(|i| i < count && alias == format!("r{i}"))
                            })
                    })
            })
    });
    if let Some(error) = reply.error
        && !(pending && error.code == "NOT_FOUND")
    {
        return Err(error);
    }
    match reply.body.get("data") {
        Some(value) if value.is_object() => Ok(value.clone()),
        _ if pending => Ok(json!({})),
        _ => Err(Error::remote("Seed observation returned no data")),
    }
}
fn observe(
    client: &graphql::Client,
    namespace: &str,
    package: &Package,
    batch: &Batch,
    revision: &str,
    uids: &mut BTreeMap<String, String>,
    end: Instant,
) -> Result<()> {
    for records in package.records[batch.start..batch.end].chunks(10) {
        let mut variables = json!({"namespace":namespace});
        let mut params = String::new();
        let mut fields = String::new();
        for (i, record) in records.iter().enumerate() {
            params.push_str(&format!(",$n{i}:String!"));
            variables[format!("n{i}")] = json!(record.name);
            fields.push_str(&"rINDEX:category(by:{namespacePath:{namespace:$namespace,name:$nINDEX}}){metadata{name namespace uid revision} spec{title parentRef{name}} body}".replace("INDEX",&i.to_string()));
        }
        loop {
            deadline(end)?;
            let reply=client.execute(&graphql::validate(json!({
                "query":format!("query SeedObserve($namespace:String!{params}){{{fields}}}"),"variables":variables
            }))?)?;
            let value = observation_data(reply, records.len())?;
            let mut pending = false;
            let mut observed = Vec::new();
            for (i, record) in records.iter().enumerate() {
                let resource = &value[format!("r{i}")];
                if resource.is_null() {
                    pending = true;
                    continue;
                }
                let text = local(fs::read_to_string(package.root.path().join(&record.path)))?;
                let (_, body) = bundle::document(&text)?;
                let uid = resource["metadata"]["uid"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| Error::remote("Missing observed seed UID"))?;
                let differences = [
                    (
                        "source revision",
                        resource["metadata"]["revision"] != revision,
                    ),
                    ("name", resource["metadata"]["name"] != record.name),
                    ("namespace", resource["metadata"]["namespace"] != namespace),
                    ("title", resource["spec"]["title"] != record.title),
                    (
                        "parent",
                        resource["spec"]["parentRef"]["name"] != json!(record.parent),
                    ),
                    ("body", resource["body"] != body),
                    ("UID", uids.get(&record.name).is_some_and(|old| old != uid)),
                ]
                .into_iter()
                .filter_map(|(field, differs)| differs.then_some(field))
                .collect::<Vec<_>>();
                if !differences.is_empty() {
                    return Err(conflict(&format!(
                        "Seed category {} differs in {}; do not overwrite or adopt it",
                        record.name,
                        differences.join(", ")
                    )));
                }
                observed.push((record.name.clone(), uid.to_owned()));
            }
            if !pending {
                uids.extend(observed);
                break;
            }
            if end.saturating_duration_since(Instant::now()) <= Duration::from_secs(1) {
                return Err(Error::unsupported(
                    "Seed resource materialization unavailable: admission may be pending or datastore state lost. Public AdmissionReports/replay are not implemented (#501/#603); retain this receipt and recover the installation or select a fresh target",
                ));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    Ok(())
}
fn add(index: &mut git2::Index, repo: &Repository, package: &Package, path: &str) -> Result<()> {
    let content = local(fs::read(package.root.path().join(path)))?;
    let id = g(repo.blob(&content))?;
    g(index.add(&IndexEntry {
        ctime: IndexTime::new(0, 0),
        mtime: IndexTime::new(0, 0),
        dev: 0,
        ino: 0,
        mode: 0o100644,
        uid: 0,
        gid: 0,
        file_size: content.len() as u32,
        id,
        flags: 0,
        flags_extended: 0,
        path: Path::new(path).as_os_str().as_bytes().to_vec(),
    }))
}
fn plan_commits(
    repo: &Repository,
    package: &Package,
    args: &SeedArgs,
    receipt: &mut Receipt,
    end: Instant,
) -> Result<()> {
    let mut index = g(git2::Index::new())?;
    let mut parent = receipt
        .base
        .as_deref()
        .map(Oid::from_str)
        .transpose()
        .map_err(|_| conflict("Invalid seed base revision"))?;
    if let Some(id) = parent {
        let commit = g(repo.find_commit(id))?;
        check(
            g(commit.tree())?.is_empty(),
            "initial seed branch is nonempty",
        )?;
    }
    let signature = g(Signature::new(
        &args.author_name,
        &args.author_email,
        &Time::new(receipt.timestamp, 0),
    ))?;
    let mut commits = Vec::new();
    for (i, batch) in receipt.batches.iter().enumerate() {
        deadline(end)?;
        if i == 0 {
            for notice in ["LICENSE", "LICENSE-SHOPIFY"] {
                add(&mut index, repo, package, notice)?;
            }
        }
        for record in &package.records[batch.start..batch.end] {
            add(&mut index, repo, package, &record.path)?;
        }
        let id = g(index.write_tree_to(repo))?;
        let tree = g(repo.find_tree(id))?;
        let parent_commit = parent
            .map(|id| repo.find_commit(id))
            .transpose()
            .map_err(|_| conflict("Missing seed parent object"))?;
        let parents: Vec<_> = parent_commit.iter().collect();
        let message = format!(
            "feat(seed): import Shopify categories {} {} ({}/{})\n\nGitStore-Seed: {}\n",
            package.version,
            package.selection,
            i + 1,
            receipt.batches.len(),
            package
                .manifest_digest
                .as_deref()
                .unwrap_or(&package.archive_digest)
        );
        let commit = g(repo.commit(None, &signature, &signature, &message, &tree, &parents))?;
        commits.push(commit.to_string());
        parent = Some(commit);
    }
    check(
        receipt.commits.is_empty() || receipt.commits == commits,
        "saved seed commit plan differs",
    )?;
    receipt.commits = commits;
    Ok(())
}
fn prefix(receipt: &Receipt, remote: Option<Oid>) -> Result<usize> {
    let remote = remote.map(|id| id.to_string());
    let prefix = if remote == receipt.base {
        0
    } else {
        receipt.commits.iter().position(|id|Some(id)==remote.as_ref()).map(|i|i+1)
            .ok_or_else(|| conflict("Remote ref no longer matches the planned seed prefix; foreign edits require explicit recovery"))?
    };
    if prefix < receipt.submitted {
        return Err(conflict(
            "Remote seed branch was rewound; refusing to resubmit accepted work",
        ));
    }
    Ok(prefix)
}

#[derive(Clone, Copy)]
enum SeedPhase {
    Preparing(usize),
    Pushing(usize),
    Saving(usize),
    Observing(usize),
    FinalCheck,
}

fn failure_progress(
    error: &mut Error,
    batches: &[Batch],
    accepted: usize,
    observed: usize,
    phase: SeedPhase,
) {
    let end = |count: usize| count.checked_sub(1).map_or(0, |index| batches[index].end);
    let accepted_end = end(accepted);
    let observed_end = end(observed);
    let (operation, unknown_end) = match phase {
        SeedPhase::Preparing(i) => (format!("preparing batch {}", i + 1), accepted_end),
        SeedPhase::Pushing(i) => {
            let uncertainty = error.submission.as_deref() == Some("unknown");
            (
                format!(
                    "{} batch {} (inventory [{}..{}))",
                    if uncertainty { "uncertain" } else { "failed" },
                    i + 1,
                    batches[i].start,
                    batches[i].end
                ),
                batches[i].end,
            )
        }
        SeedPhase::Saving(i) => (format!("saving receipt for batch {}", i + 1), accepted_end),
        SeedPhase::Observing(i) => (format!("observing batch {}", i + 1), accepted_end),
        SeedPhase::FinalCheck => ("final target check".to_owned(), accepted_end),
    };
    let total = batches.last().map_or(0, |batch| batch.end);
    error.message.push_str(&format!(
        "; stopped at {operation}; observed inventory [0..{observed_end}), transport-accepted [0..{accepted_end}), unattempted [{unknown_end}..{total}); inventory indices are zero-based, end-exclusive"
    ));
}

fn with_target_preflight<T>(format: &str, execute: impl FnOnce() -> Result<T>) -> Result<T> {
    match format {
        "gitstore.seed/v1" => execute(),
        "gitstore.seed/v2" => Err(Error::unsupported(
            "a deployment-qualified v2 target profile, target capability and permission evidence, authoritative binding of the authenticated GraphQL and Git principals for access review, and conflict checks; RBAC also requires trusted group mapping",
        )),
        _ => Err(Error::unsupported("verified seed package format")),
    }
}

fn target_identity(target: &Value, namespace: &str, repository: &str) -> Result<()> {
    check(
        target["id"].as_str().is_some_and(|id| !id.is_empty())
            && target["metadata"]["uid"]
                .as_str()
                .is_some_and(|uid| !uid.is_empty())
            && target["metadata"]["namespace"] == namespace
            && target["metadata"]["name"] == repository,
        "target repository identity is unavailable or mismatched",
    )
}

pub fn dispatch(cli: &Cli, effective: &Effective, args: &SeedArgs) -> Result<Value> {
    let end = Instant::now() + cli.timeout();
    let early_acquired = if args.dry_run {
        Some(crate::seed_source::acquire(args, end)?)
    } else {
        None
    };
    if let Some(crate::seed_source::AcquiredPackage::V2 {
        package,
        manifest_digest,
    }) = &early_acquired
    {
        return v2_preview(
            package,
            manifest_digest.as_deref(),
            args.batch_size as usize,
            args.batch_bytes as u64,
            cli.format(),
        );
    }
    if !config::alpha12_or_later(effective.context.contract_profile.as_deref()) {
        return Err(Error::unsupported(
            "Seed requires the explicitly verified alpha.12 target contract, including repository-scoped namespace inference",
        ));
    }
    for value in [&args.author_name, &args.author_email] {
        if value.trim().is_empty()
            || value.contains(['\n', '\r', '\0', '<', '>'])
            || value.len() > 254
        {
            return Err(Error::usage(
                "Supply an explicit valid seed Git author/committer identity",
            ));
        }
    }
    if !args.author_email.contains('@') {
        return Err(Error::usage("Seed author email must contain @"));
    }
    Signature::new(&args.author_name, &args.author_email, &Time::new(0, 0))
        .map_err(|_| Error::usage("Invalid seed Git author/committer identity"))?;
    let namespace = effective.namespace()?;
    let repository = effective
        .context
        .repository
        .as_deref()
        .ok_or_else(|| Error::usage("Select the seed --repository"))?;
    let url = git::repository_url(effective, repository)?;
    let branch = effective
        .context
        .git_ref
        .as_deref()
        .ok_or_else(|| Error::usage("Select the seed --ref explicitly"))?;
    let branch = if branch.starts_with("refs/") {
        branch.to_owned()
    } else {
        format!("refs/heads/{branch}")
    };
    check(
        branch.starts_with("refs/heads/") && git2::Reference::is_valid_name(&branch),
        "seed ref must be a branch",
    )?;
    let client = graphql::Client::for_seed(
        &effective.context.endpoint,
        credentials::token(cli, effective)?,
        cli.timeout(),
    )?;
    let target = query(&client,"query SeedRepository($by:RepositoryBy!){repository(by:$by){id metadata{name namespace uid}}}".into(),json!({"by":{"namespacePath":{"namespace":namespace,"name":repository}}}))?;
    let target = &target["repository"];
    target_identity(target, namespace, repository)?;
    let acquired = match early_acquired {
        Some(acquired) => acquired,
        None => crate::seed_source::acquire(args, end)?,
    };
    let format = match &acquired {
        crate::seed_source::AcquiredPackage::V1(_) => "gitstore.seed/v1",
        crate::seed_source::AcquiredPackage::V2 { .. } => "gitstore.seed/v2",
    };
    with_target_preflight(format, || {
        let package = match acquired {
            crate::seed_source::AcquiredPackage::V1(package) => package,
            crate::seed_source::AcquiredPackage::V2 { .. } => {
                return Err(Error::unsupported("v2 seed submission"));
            }
        };
        execute_v1(
            PreparedTarget {
                effective,
                args,
                namespace,
                repository,
                url,
                branch,
                client,
                target,
                end,
            },
            package,
        )
    })
}

struct PreparedTarget<'a> {
    effective: &'a Effective,
    args: &'a SeedArgs,
    namespace: &'a str,
    repository: &'a str,
    url: String,
    branch: String,
    client: graphql::Client,
    target: &'a Value,
    end: Instant,
}

fn execute_v1(prepared: PreparedTarget<'_>, package: Package) -> Result<Value> {
    let PreparedTarget {
        effective,
        args,
        namespace,
        repository,
        url,
        branch,
        client,
        target,
        end,
    } = prepared;
    let batches = batches(&package, args.batch_size as usize, args.batch_bytes as u64)?;
    let scope = json!({"endpoint":effective.context.endpoint,"gitURL":url,"namespace":namespace,"repository":repository,"repositoryID":target["id"],"repositoryUID":target["metadata"]["uid"],"ref":branch,
        "profile":effective.context.contract_profile,"account":effective.context.account,"issuer":effective.context.accounts[&effective.context.account].issuer,
        "gitIdentity":effective.context.git_auth.as_ref().map(|a|json!({"mechanism":a.mechanism,"account":a.account,"issuer":a.issuer})),
        "authorName":args.author_name,"authorEmail":args.author_email,"selection":package.selection,"archiveDigest":package.archive_digest,"manifestDigest":package.manifest_digest,
        "batchSize":args.batch_size,"batchBytes":args.batch_bytes});
    let scratch = bundle::temporary()?;
    let requested = if args.dry_run {
        scratch.path()
    } else {
        args.state_dir
            .as_deref()
            .ok_or_else(|| Error::usage("Select --state-dir"))?
    };
    check(
        requested.is_absolute(),
        "seed state directory must be absolute",
    )?;
    let parent = requested
        .parent()
        .ok_or_else(|| Error::usage("Invalid seed state directory"))?;
    let directory = local(parent.canonicalize())?.join(
        requested
            .file_name()
            .ok_or_else(|| Error::usage("Invalid seed state directory"))?,
    );
    let _lock = lock(&directory)?;
    let path = directory.join("receipt.json");
    let existing_receipt = receipt_exists(&directory)?;
    let mut receipt: Receipt = if existing_receipt {
        if !args.resume {
            return Err(conflict(
                "Seed receipt already exists; use --resume with identical inputs",
            ));
        }
        let record: Receipt = serde_json::from_value(input::json(&input::protected(&path)?)?)
            .map_err(|_| conflict("Invalid seed receipt"))?;
        check(
            record.version == 1 && record.scope == scope && record.batches == batches,
            "resume target/artifact/author/plan changed",
        )?;
        record
    } else {
        if args.resume {
            return Err(Error::usage("No seed receipt to resume"));
        }
        Receipt {
            version: 1,
            scope: scope.clone(),
            base: None,
            timestamp: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| Error::usage("Invalid clock"))?
                .as_secs() as i64,
            batches: batches.clone(),
            commits: Vec::new(),
            submitted: 0,
            uids: BTreeMap::new(),
        }
    };
    let git_path = directory.join("repository.git");
    if git_path.exists() {
        let metadata = local(fs::symlink_metadata(&git_path))?;
        check(
            metadata.is_dir() && !metadata.file_type().is_symlink(),
            "unsafe seed repository",
        )?;
    }
    let mut init = git2::RepositoryInitOptions::new();
    init.bare(true).external_template(false);
    let repo = g(Repository::init_opts(&git_path, &init))?;
    let mut remote = git::seed::fetch(
        &repo,
        effective,
        &url,
        &branch,
        end.saturating_duration_since(Instant::now()),
    )?;
    if !existing_receipt {
        if let Some(id) = remote {
            check(
                g(g(repo.find_commit(id))?.tree())?.is_empty(),
                "initial seed target branch is nonempty",
            )?;
        }
        receipt.base = remote.map(|id| id.to_string());
    }
    let accepted = if receipt.commits.is_empty() {
        0
    } else {
        prefix(&receipt, remote)?
    };
    let allowed: BTreeSet<_> = package
        .records
        .iter()
        .take(if accepted == 0 {
            0
        } else {
            receipt.batches[accepted - 1].end
        })
        .map(|r| r.name.clone())
        .collect();
    let names = namespace_names(&client, namespace, end)?;
    if !names.is_subset(&allowed) {
        return Err(conflict(
            "Namespace contains categories not owned by this seed prefix; use an empty namespace",
        ));
    }
    let summary = json!({"selection":package.selection,"datasetVersion":package.version,"manifestDigest":package.manifest_digest,"archiveDigest":package.archive_digest,"requirements":package.requirements,
        "target":scope,"resources":package.records.len(),"batches":batches,"acceptedBatches":accepted,"admission":"unverified","readiness":"unverified","materialization":"unobserved","writeAuthorization":"enforced-on-push"});
    if args.dry_run {
        let mut value = summary;
        value["submission"] = json!("not-submitted");
        value["dryRun"] = json!(true);
        value["conflicts"] = json!([]);
        return Ok(value);
    }
    plan_commits(&repo, &package, args, &mut receipt, end)?;
    receipt.submitted = accepted;
    save(&directory, &receipt)?; // Every planned SHA is durable before the first push.
    let mut accepted_count = accepted;
    let mut observed_count = 0;
    let mut phase = SeedPhase::Preparing(0);
    let result = (|| {
        for i in 0..receipt.batches.len() {
            phase = SeedPhase::Preparing(i);
            deadline(end)?;
            let commit = Oid::from_str(&receipt.commits[i])
                .map_err(|_| conflict("Invalid saved seed revision"))?;
            if i >= accepted {
                let actual = git::seed::fetch(
                    &repo,
                    effective,
                    &url,
                    &branch,
                    end.saturating_duration_since(Instant::now()),
                )?;
                if actual != remote {
                    return Err(conflict("Remote seed branch changed before push"));
                }
                eprintln!(
                    "seed: submitting batch {}/{} ({} resources)",
                    i + 1,
                    receipt.batches.len(),
                    receipt.batches[i].end - receipt.batches[i].start
                );
                phase = SeedPhase::Pushing(i);
                git::seed::push(
                    &repo,
                    effective,
                    &url,
                    &branch,
                    remote,
                    commit,
                    end.saturating_duration_since(Instant::now()),
                )?;
                remote = Some(commit);
                receipt.submitted = i + 1;
                accepted_count = i + 1;
                phase = SeedPhase::Saving(i);
                save(&directory, &receipt)?;
            }
            phase = SeedPhase::Observing(i);
            observe(
                &client,
                namespace,
                &package,
                &receipt.batches[i],
                &format!(
                    "{}@sha1:{}",
                    branch
                        .strip_prefix("refs/heads/")
                        .expect("validated branch"),
                    receipt.commits[i]
                ),
                &mut receipt.uids,
                end,
            )?;
            observed_count = i + 1;
            phase = SeedPhase::Saving(i);
            save(&directory, &receipt)?;
        }
        phase = SeedPhase::FinalCheck;
        let final_head = git::seed::fetch(
            &repo,
            effective,
            &url,
            &branch,
            end.saturating_duration_since(Instant::now()),
        )?;
        if final_head != remote {
            return Err(conflict(
                "Remote seed branch changed during final observation",
            ));
        }
        let mut value = summary;
        value["submission"] = json!("accepted");
        value["materialization"] = json!("observed");
        value["revision"] = json!(remote.map(|id| id.to_string()));
        value["acceptedBatches"] = json!(receipt.batches.len());
        value["newPushes"] = json!(receipt.batches.len() - accepted);
        value["receipt"] = json!(path);
        Ok(value)
    })();
    result.map_err(|mut error: Error| {
        failure_progress(
            &mut error,
            &receipt.batches,
            accepted_count,
            observed_count,
            phase,
        );
        if matches!(phase, SeedPhase::Pushing(_)) && error.submission.as_deref() != Some("unknown")
        {
            error.revision = remote.map(|id| id.to_string());
        } else if error.revision.is_none() {
            error.revision = remote.map(|id| id.to_string());
        }
        if error.submission.is_none() && accepted_count > 0 {
            error.submission = Some("partial-or-unobserved".into());
        }
        error
            .message
            .push_str("; retain the seed state directory and resume with identical arguments");
        error
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    fn args() -> SeedArgs {
        let cli = Cli::parse_from([
            "gs",
            "seed",
            "--dry-run",
            "--author-name",
            "Operator",
            "--author-email",
            "operator@example.test",
        ]);
        let crate::cli::Command::Seed(args) = cli.command else {
            panic!()
        };
        args
    }
    fn receipt(package: &Package) -> Receipt {
        Receipt {
            version: 1,
            scope: json!({"artifact":package.manifest_digest}),
            base: None,
            timestamp: 1000,
            batches: batches(package, 1, 1048576).unwrap(),
            commits: vec![],
            submitted: 0,
            uids: BTreeMap::new(),
        }
    }
    fn v2_fixture() -> bundle::V2Package {
        let root = bundle::temporary().unwrap();
        let first = b"root resource";
        let second = b"dependent resource";
        fs::write(root.path().join("resources-root.md"), first).unwrap();
        fs::write(root.path().join("resources-child.md"), second).unwrap();
        bundle::V2Package {
            root,
            resources: vec![
                bundle::V2Resource {
                    path: "resources-root.md".into(),
                    api_version: "catalog.gitstore.dev/v1beta1".into(),
                    kind: "CategoryTaxonomy".into(),
                    name: "root".into(),
                    bytes: first.len() as u64,
                    sha256: bundle::hash(first),
                    depends_on: vec![],
                },
                bundle::V2Resource {
                    path: "resources-child.md".into(),
                    api_version: "catalog.gitstore.dev/v1beta1".into(),
                    kind: "CategoryTaxonomy".into(),
                    name: "child".into(),
                    bytes: second.len() as u64,
                    sha256: bundle::hash(second),
                    depends_on: vec!["resources-root.md".into()],
                },
            ],
            archive_digest: format!("sha256:{}", "a".repeat(64)),
            dataset: "fixture".into(),
            selection: "example".into(),
            version: "1.0.0".into(),
            requirements: json!({"groups":["system:group:readers"]}),
        }
    }
    #[test]
    fn v2_preview_is_bounded_dependency_ordered_and_rechecks_staged_content() {
        let package = v2_fixture();
        let preview = v2_preview(&package, None, 10, 1024, crate::cli::Format::Json).unwrap();
        assert_eq!(preview["format"], "gitstore.seed/v2");
        assert_eq!(preview["planOnly"], true);
        assert_eq!(preview["submission"], "not-submitted");
        assert_eq!(preview["targetComparison"], "not-performed");
        assert_eq!(preview["identityBinding"], "not-verified");
        assert_eq!(preview["permissionReview"], "not-performed");
        assert_eq!(preview["groupMembership"], "not-inferred");
        assert_eq!(preview["requirements"]["groups"][0], "system:group:readers");
        assert_eq!(preview["resourcePlan"].as_array().unwrap().len(), 2);
        assert_eq!(preview["batches"].as_array().unwrap().len(), 2);
        assert_eq!(preview["batches"][0]["start"], 0);
        assert_eq!(preview["batches"][0]["end"], 1);
        assert_eq!(preview["batches"][1]["start"], 1);
        assert_eq!(preview["batches"][1]["end"], 2);
        let table = v2_preview(&package, None, 10, 1024, crate::cli::Format::Table).unwrap();
        assert_eq!(table["batchCount"], 2);
        assert!(table.get("resourcePlan").is_none());
        let yaml = v2_preview(&package, None, 10, 1024, crate::cli::Format::Yaml).unwrap();
        assert_eq!(yaml["resourcePlan"].as_array().unwrap().len(), 2);
        assert!(v2_batches(&package, 10, 1).is_err());
        assert!(v2_batches(&package, 0, 1024).is_err());

        fs::write(
            package.root.path().join("resources-child.md"),
            "changed content",
        )
        .unwrap();
        assert!(
            v2_preview(&package, None, 10, 1024, crate::cli::Format::Json)
                .unwrap_err()
                .message
                .contains("changed during preview")
        );
    }
    #[test]
    fn deterministic_plan_parent_batches_and_lost_reply_prefix() {
        let package = bundle::tests::fixture();
        let temp = tempfile::tempdir().unwrap();
        let repo = Repository::init_bare(temp.path()).unwrap();
        let mut saved = receipt(&package);
        plan_commits(
            &repo,
            &package,
            &args(),
            &mut saved,
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(saved.commits.len(), 3);
        let first = repo
            .find_commit(Oid::from_str(&saved.commits[0]).unwrap())
            .unwrap();
        assert_eq!(first.parent_count(), 0);
        assert!(
            first
                .tree()
                .unwrap()
                .get_path(Path::new("categories/gc/gc.md"))
                .is_ok()
        );
        assert!(
            first
                .tree()
                .unwrap()
                .get_path(Path::new("categories/gc/gc-1.md"))
                .is_err()
        );
        let second = repo
            .find_commit(Oid::from_str(&saved.commits[1]).unwrap())
            .unwrap();
        assert_eq!(second.parent_id(0).unwrap(), first.id());
        let planned = saved.commits.clone();
        plan_commits(
            &repo,
            &package,
            &args(),
            &mut saved,
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(saved.commits, planned);
        // Receipt still says zero: response was lost after the server accepted batch 2.
        assert_eq!(prefix(&saved, Some(second.id())).unwrap(), 2);
        saved.submitted = 2;
        assert!(prefix(&saved, Some(first.id())).is_err());
        assert!(prefix(&saved, None).is_err());
        assert!(prefix(&saved, Some(Oid::from_bytes(&[7; 20]).unwrap())).is_err());
        saved.commits[0] = "0".repeat(40);
        assert!(
            plan_commits(
                &repo,
                &package,
                &args(),
                &mut saved,
                Instant::now() + Duration::from_secs(5)
            )
            .is_err()
        );
    }
    #[test]
    fn dry_run_staging_satisfies_private_state_policy() {
        let scratch = bundle::temporary().unwrap();
        let path = scratch.path().canonicalize().unwrap();
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o700);
        assert!(lock(&path).is_ok());
    }
    #[test]
    fn private_state_lock_and_atomic_receipt_roundtrip() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().canonicalize().unwrap().join("seed");
        let held = lock(&dir).unwrap();
        assert!(lock(&dir).is_err());
        let package = bundle::tests::fixture();
        let saved = receipt(&package);
        save(&dir, &saved).unwrap();
        let parsed: Receipt =
            serde_json::from_str(&input::protected(&dir.join("receipt.json")).unwrap()).unwrap();
        assert_eq!(parsed.scope, saved.scope);
        assert_eq!(
            fs::metadata(dir.join("receipt.json")).unwrap().mode() & 0o777,
            0o600
        );
        drop(held);
        assert!(lock(&dir).is_ok());
        fs::remove_file(dir.join("lock")).unwrap();
        std::os::unix::fs::symlink(dir.join("receipt.json"), dir.join("lock")).unwrap();
        assert!(lock(&dir).is_err());
    }
    #[test]
    fn unrelated_state_files_and_linked_receipts_are_preserved_and_rejected() {
        let root = bundle::temporary().unwrap();
        let path = root.path().canonicalize().unwrap();
        let _held = lock(&path).unwrap();
        assert!(!receipt_exists(&path).unwrap());
        fs::write(path.join("keep"), "unrelated").unwrap();
        assert!(receipt_exists(&path).is_err());
        assert_eq!(fs::read_to_string(path.join("keep")).unwrap(), "unrelated");
        fs::remove_file(path.join("keep")).unwrap();
        save(&path, &receipt(&bundle::tests::fixture())).unwrap();
        assert!(receipt_exists(&path).unwrap());
        fs::hard_link(path.join("receipt.json"), path.join("linked")).unwrap();
        assert!(receipt_exists(&path).is_err());
    }
    #[test]
    fn batch_boundaries_bound_documents_and_bytes() {
        let package = bundle::tests::fixture();
        let plan = batches(&package, 2, 1048576).unwrap();
        assert_eq!((plan[0].start, plan[0].end), (0, 1));
        assert_eq!((plan[1].start, plan[1].end), (1, 3));
        let bytes = package.records[0].bytes;
        assert!(batches(&package, 2, bytes - 1).is_err());
        assert!(
            plan.iter()
                .all(|b| b.end - b.start <= 2 && b.bytes <= 1048576)
        );
    }
    #[test]
    fn failure_progress_distinguishes_rejection_uncertainty_and_observation() {
        let batches = vec![
            Batch {
                start: 0,
                end: 2,
                bytes: 1,
            },
            Batch {
                start: 2,
                end: 4,
                bytes: 1,
            },
            Batch {
                start: 4,
                end: 5,
                bytes: 1,
            },
        ];
        let mut rejected = conflict("push rejected");
        failure_progress(&mut rejected, &batches, 1, 1, SeedPhase::Pushing(1));
        assert!(
            rejected
                .message
                .contains("failed batch 2 (inventory [2..4))")
        );
        assert!(rejected.message.contains("transport-accepted [0..2)"));
        assert!(rejected.message.contains("unattempted [4..5)"));

        let mut uncertain = Error::remote("push response lost").uncertain();
        failure_progress(&mut uncertain, &batches, 1, 1, SeedPhase::Pushing(1));
        assert!(
            uncertain
                .message
                .contains("uncertain batch 2 (inventory [2..4))")
        );
        assert!(uncertain.message.contains("unattempted [4..5)"));
        assert_eq!(uncertain.submission.as_deref(), Some("unknown"));

        let mut pending = Error::remote("not observed");
        failure_progress(&mut pending, &batches, 2, 1, SeedPhase::Observing(1));
        assert!(pending.message.contains("observed inventory [0..2)"));
        assert!(pending.message.contains("transport-accepted [0..4)"));
        assert!(pending.message.contains("unattempted [4..5)"));
    }
    #[test]
    fn v2_preflight_rejects_before_any_submission() {
        use std::cell::Cell;
        let writes = Cell::new(0);
        let submit = || {
            writes.set(writes.get() + 1);
            Ok(())
        };
        let error = with_target_preflight("gitstore.seed/v2", submit).unwrap_err();
        assert_eq!(error.code, "UNSUPPORTED");
        assert!(
            error
                .message
                .contains("authenticated GraphQL and Git principals")
        );
        assert!(
            error
                .message
                .contains("target capability and permission evidence")
        );
        assert!(error.message.contains("conflict checks"));
        assert!(error.message.contains("trusted group mapping"));
        assert_eq!(writes.get(), 0);
        assert!(with_target_preflight("gitstore.seed/v3", submit).is_err());
        assert_eq!(writes.get(), 0);
        with_target_preflight("gitstore.seed/v1", submit).unwrap();
        assert_eq!(writes.get(), 1);
    }
    #[test]
    fn repository_target_requires_exact_namespace_and_incarnation() {
        let target = json!({"id":"gid://repo/1","metadata":{"uid":"uid-1","namespace":"shop","name":"catalog"}});
        assert!(target_identity(&target, "shop", "catalog").is_ok());
        assert!(target_identity(&target, "other", "catalog").is_err());
        assert!(target_identity(&target, "shop", "other").is_err());
        let mut missing = target.clone();
        missing["metadata"]["uid"] = Value::Null;
        assert!(target_identity(&missing, "shop", "catalog").is_err());
        missing["metadata"]["uid"] = json!("");
        assert!(target_identity(&missing, "shop", "catalog").is_err());
        missing["metadata"]["uid"] = json!("uid-1");
        missing["id"] = json!("");
        assert!(target_identity(&missing, "shop", "catalog").is_err());
    }
    #[test]
    fn seed_reads_retry_throttling_but_mutations_are_never_retried() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/graphql", server.server_addr());
        let handle = std::thread::spawn(move || {
            for i in 0..5 {
                let request = server.recv().unwrap();
                let mut response = tiny_http::Response::from_string(if i == 3 {
                    r#"{"data":{"ok":true}}"#
                } else {
                    "{}"
                })
                .with_status_code(if i == 3 { 200 } else { 429 });
                response.add_header(tiny_http::Header::from_bytes("Retry-After", "0").unwrap());
                request.respond(response).unwrap();
            }
        });
        let client = graphql::Client::for_seed(
            &endpoint,
            credentials::Secret::new("synthetic".into()).unwrap(),
            Duration::from_secs(5),
        )
        .unwrap();
        let read = graphql::validate(json!({"query":"query{ok}"})).unwrap();
        assert_eq!(client.execute(&read).unwrap().body["data"]["ok"], true);
        let mutation = graphql::validate(json!({"query":"mutation{write}"})).unwrap();
        let failure = match client.execute(&mutation) {
            Err(error) => error,
            Ok(_) => panic!("mutation unexpectedly accepted"),
        };
        assert_eq!(failure.submission.as_deref(), Some("unknown"));
        assert!(failure.message.contains("429"));
        handle.join().unwrap();
    }
    #[test]
    fn only_alias_scoped_structured_not_found_is_pending() {
        let pending = json!({"data":{"r0":null},"errors":[{"path":["r0"],"extensions":{"code":"NOT_FOUND"}}]});
        let error = Error::new(4, "NOT_FOUND", "missing");
        assert!(
            observation_data(
                graphql::Reply {
                    body: pending.clone(),
                    error: Some(error.clone())
                },
                1
            )
            .is_ok()
        );
        for path in [json!(["r1"]), json!(["categories"]), json!(["r0", "body"])] {
            let mut value = pending.clone();
            value["errors"][0]["path"] = path;
            assert!(
                observation_data(
                    graphql::Reply {
                        body: value,
                        error: Some(error.clone())
                    },
                    1
                )
                .is_err()
            );
        }
        let mut forbidden = pending.clone();
        forbidden["errors"][0]["extensions"]["code"] = json!("FORBIDDEN");
        assert_eq!(
            observation_data(
                graphql::Reply {
                    body: forbidden,
                    error: Some(Error::auth("denied"))
                },
                1
            )
            .unwrap_err()
            .exit,
            3
        );
        assert_eq!(
            observation_data(
                graphql::Reply {
                    body: pending,
                    error: Some(Error::auth("denied"))
                },
                1
            )
            .unwrap_err()
            .exit,
            3
        );
    }
    #[test]
    fn observation_rejects_uid_change_and_missing_materialization() {
        let package = bundle::tests::fixture();
        let record = &package.records[0];
        let (_, body) =
            bundle::document(&fs::read_to_string(package.root.path().join(&record.path)).unwrap())
                .map(|(f, b)| (f, b.to_owned()))
                .unwrap();
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/graphql", server.server_addr());
        let name = record.name.clone();
        let title = record.title.clone();
        let handle = std::thread::spawn(move || {
            for i in 0..2 {
                let request = server.recv().unwrap();
                let value = if i == 0 {
                    json!({"metadata":{"name":name,"namespace":"shop","uid":"new-uid","revision":"revision"},"spec":{"title":title,"parentRef":null},"body":body})
                } else {
                    Value::Null
                };
                request
                    .respond(tiny_http::Response::from_string(
                        json!({"data":{"r0":value}}).to_string(),
                    ))
                    .unwrap();
            }
        });
        let client = graphql::Client::anonymous(&endpoint, Duration::from_secs(5)).unwrap();
        let batch = Batch {
            start: 0,
            end: 1,
            bytes: record.bytes,
        };
        let mut uids = BTreeMap::from([(record.name.clone(), "original-uid".into())]);
        assert_eq!(
            observe(
                &client,
                "shop",
                &package,
                &batch,
                "revision",
                &mut uids,
                Instant::now() + Duration::from_secs(5)
            )
            .unwrap_err()
            .exit,
            5
        );
        let error = observe(
            &client,
            "shop",
            &package,
            &batch,
            "revision",
            &mut uids,
            Instant::now() + Duration::from_millis(900),
        )
        .unwrap_err();
        assert_eq!(error.exit, 6);
        assert!(error.message.contains("datastore state lost"));
        handle.join().unwrap();
    }
}
