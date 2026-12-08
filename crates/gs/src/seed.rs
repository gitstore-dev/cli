//! Resumable seed submission for v1 and supported v2 resource packages.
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
    let mut length = 0u64;
    for path in &package.notice_files {
        length = length
            .checked_add(local(fs::metadata(package.root.path().join(path)))?.len())
            .ok_or_else(|| Error::usage("Seed batch byte count overflow"))?;
    }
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
    let mut length = package.notices.iter().try_fold(0u64, |total, notice| {
        total
            .checked_add(notice.bytes)
            .ok_or_else(|| Error::usage("V2 batch byte count overflow"))
    })?;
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
    attest_group: &[String],
) -> Result<Value> {
    let batches = v2_batches(package, count, bytes)?;
    let detailed = matches!(format, crate::cli::Format::Json | crate::cli::Format::Yaml);
    let mut resources = Vec::with_capacity(if detailed { package.resources.len() } else { 0 });
    for notice in &package.notices {
        let path = package.root.path().join(&notice.path);
        let metadata = fs::symlink_metadata(&path)
            .map_err(|_| Error::usage("Verified v2 notice is unavailable"))?;
        check(
            metadata.is_file()
                && !metadata.file_type().is_symlink()
                && metadata.len() == notice.bytes,
            "verified v2 notice changed during preview",
        )?;
        let content =
            fs::read(&path).map_err(|_| Error::usage("Verified v2 notice is unavailable"))?;
        check(
            content.len() as u64 == notice.bytes && bundle::hash(&content) == notice.sha256,
            "verified v2 notice changed during preview",
        )?;
    }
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
        "previewCompleteness":"partial-local-only",
        "importSafety":"not-established",
        "targetComparison":"not-performed",
        "targetIdentity":"not-checked",
        "targetCapability":"not-verified",
        "identityBinding":"not-verified",
        "authorization":"not-reviewed",
        "permissionReview":"not-performed",
        "conflicts":"not-checked",
        "deploymentQualification":"not-checked",
        "groupMembership":"not-inferred",
        "groupAttestation":group_attestation_value(
            package.requirements["groups"].as_array().unwrap(),
            attest_group,
        ),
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

fn group_attestation_value(required: &[Value], provided: &[String]) -> Value {
    let required = required
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    let provided_set = provided.iter().cloned().collect::<BTreeSet<_>>();
    let missing = required
        .difference(&provided_set)
        .cloned()
        .collect::<Vec<_>>();
    let unexpected = provided_set
        .difference(&required)
        .cloned()
        .collect::<Vec<_>>();
    let duplicates = provided.len() != provided_set.len();
    let status = if required.is_empty() {
        "not-required"
    } else if missing.is_empty() && unexpected.is_empty() && !duplicates {
        "operator-attested-not-server-verified"
    } else if provided.is_empty() {
        "not-provided"
    } else {
        "mismatch"
    };
    json!({
        "status":status,
        "serverVerified":false,
        "requiredGroups":required.into_iter().collect::<Vec<_>>(),
        "acknowledgedGroups":provided_set.iter().cloned().collect::<Vec<_>>(),
        "missing":missing,
        "unexpected":unexpected,
        "duplicates":duplicates
    })
}

fn validate_group_attestation(
    package: &bundle::V2Package,
    attest_group: &[String],
) -> Result<Value> {
    let required = package.requirements["groups"]
        .as_array()
        .ok_or_else(|| Error::usage("V2 package has no validated group requirement list"))?;
    let value = group_attestation_value(required, attest_group);
    check(
        value["duplicates"] == false,
        "repeat each --attest-group identifier only once",
    )?;
    check(
        value["missing"].as_array().is_some_and(Vec::is_empty)
            && value["unexpected"].as_array().is_some_and(Vec::is_empty),
        "Supply --attest-group exactly once for every v2 required Group identifier; acknowledgements are operator attestations, not server verification",
    )?;
    Ok(value)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RbacReceipt {
    version: u32,
    scope: Value,
    statuses: BTreeMap<String, String>,
    preexisting_bindings: BTreeMap<String, Vec<String>>,
}

fn save_rbac_receipt(directory: &Path, receipt: &RbacReceipt) -> Result<()> {
    let mut file = local(tempfile::NamedTempFile::new_in(directory))?;
    local(
        file.write_all(
            &serde_json::to_vec_pretty(receipt)
                .map_err(|_| Error::usage("Cannot encode RBAC seed receipt"))?,
        ),
    )?;
    local(file.as_file().sync_all())?;
    file.persist(directory.join("receipt.json"))
        .map_err(|_| Error::usage("Cannot persist RBAC seed receipt"))?;
    local(File::open(directory))?
        .sync_all()
        .map_err(|_| Error::usage("Cannot sync RBAC seed state"))
}

fn rbac_expected_spec(package: &bundle::V2Package, resource: &bundle::V2Resource) -> Result<Value> {
    let content = local(fs::read(package.root.path().join(&resource.path)))?;
    check(
        content.len() as u64 == resource.bytes && bundle::hash(&content) == resource.sha256,
        "verified RBAC resource changed before submission",
    )?;
    let text = std::str::from_utf8(&content)
        .map_err(|_| Error::usage("Verified RBAC resource is not UTF-8"))?;
    let document: Value =
        serde_saphyr::from_str(text).map_err(|_| Error::usage("Invalid verified RBAC YAML"))?;
    check(
        document["apiVersion"] == bundle::V2_RBAC_API
            && document["kind"] == resource.kind
            && document["metadata"]["name"] == resource.name,
        "verified RBAC resource identity changed",
    )?;
    let mut spec = document["spec"].clone();
    if resource.kind == "RoleBinding" {
        spec["roleRef"]["kind"] = json!("ROLE");
        if let Some(subjects) = spec["subjects"].as_array_mut() {
            for subject in subjects {
                subject["kind"] = json!("GROUP");
            }
        }
    }
    Ok(spec)
}

fn string_list(value: &Value) -> Option<Vec<String>> {
    let mut values = value
        .as_array()?
        .iter()
        .map(|value| value.as_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>()?;
    values.sort();
    Some(values)
}

fn normalized_rbac_spec(kind: &str, spec: &Value) -> Option<Value> {
    if kind == "Role" {
        let rules = spec["rules"].as_array()?;
        let rules = rules
            .iter()
            .map(|rule| {
                Some(json!({
                    "resources":string_list(&rule["resources"])?,
                    "verbs":string_list(&rule["verbs"])?,
                    "resourceNames":rule.get("resourceNames").filter(|value| !value.is_null()).and_then(string_list).unwrap_or_default(),
                    "when":rule.get("when").filter(|value| !value.is_null()).and_then(Value::as_array).cloned().unwrap_or_default()
                }))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(json!({"rules":rules}))
    } else {
        let role_ref = &spec["roleRef"];
        let mut subjects = spec["subjects"].as_array()?.clone();
        subjects.sort_by_key(Value::to_string);
        Some(json!({
            "roleRef":{"kind":role_ref["kind"],"name":role_ref["name"]},
            "subjects":subjects
        }))
    }
}

fn rbac_resource_query(
    client: &graphql::Client,
    namespace: &str,
    resource: &bundle::V2Resource,
) -> Result<Option<Value>> {
    let (field, query_text) = if resource.kind == "Role" {
        (
            "role",
            "query SeedRole($by:RoleBy!){role(by:$by){apiVersion kind metadata{name namespace uid resourceVersion} spec{rules{resources verbs resourceNames when{token attribute{attr op value values}}}}}}",
        )
    } else {
        (
            "roleBinding",
            "query SeedRoleBinding($by:RoleBindingBy!){roleBinding(by:$by){apiVersion kind metadata{name namespace uid resourceVersion} spec{roleRef{kind name} subjects{kind name}}}}",
        )
    };
    let request = graphql::validate(json!({
        "query":query_text,
        "variables":{"by":{"namespacePath":{"namespace":namespace,"name":resource.name}}}
    }))?;
    let reply = client.execute(&request)?;
    if let Some(error) = reply.error {
        let exactly_scoped_not_found = error.code == "NOT_FOUND"
            && reply.body["data"][field].is_null()
            && reply.body["errors"].as_array().is_some_and(|errors| {
                errors.len() == 1
                    && errors[0]["path"] == json!([field])
                    && errors[0]["extensions"]["code"] == "NOT_FOUND"
            });
        if exactly_scoped_not_found {
            return Ok(None);
        }
        return Err(error);
    }
    let data = reply
        .body
        .get("data")
        .filter(|value| value.is_object())
        .ok_or_else(|| Error::remote("RBAC target read returned no data"))?;
    match data.get(field) {
        Some(Value::Null) => Ok(None),
        Some(value) if value.is_object() => Ok(Some(value.clone())),
        _ => Err(Error::remote("RBAC target read returned an invalid object")),
    }
}

fn rbac_resource_matches(
    current: &Value,
    resource: &bundle::V2Resource,
    namespace: &str,
    expected_spec: &Value,
) -> bool {
    current["apiVersion"] == bundle::V2_RBAC_API
        && current["kind"] == resource.kind
        && current["metadata"]["name"] == resource.name
        && current["metadata"]["namespace"] == namespace
        && normalized_rbac_spec(&resource.kind, &current["spec"])
            == normalized_rbac_spec(&resource.kind, expected_spec)
}

fn preexisting_role_bindings(
    client: &graphql::Client,
    namespace: &str,
    role_name: &str,
) -> Result<Vec<String>> {
    let mut after = None::<String>;
    let mut matching = BTreeSet::new();
    for _ in 0..1000 {
        let data = query(
            client,
            "query SeedRoleBindings($namespace:String!,$first:Int!,$after:String){roleBindings(namespace:$namespace,first:$first,after:$after){edges{node{metadata{name} spec{roleRef{kind name}}}} pageInfo{hasNextPage endCursor}}}".into(),
            json!({"namespace":namespace,"first":100,"after":after}),
        )?;
        let connection = &data["roleBindings"];
        let edges = connection["edges"]
            .as_array()
            .ok_or_else(|| Error::remote("RBAC binding list returned invalid data"))?;
        for edge in edges {
            let node = &edge["node"];
            if node["spec"]["roleRef"]["kind"] == "ROLE"
                && node["spec"]["roleRef"]["name"] == role_name
            {
                let name = node["metadata"]["name"]
                    .as_str()
                    .ok_or_else(|| Error::remote("RBAC binding has no name"))?;
                matching.insert(name.to_owned());
            }
        }
        if connection["pageInfo"]["hasNextPage"] != true {
            return Ok(matching.into_iter().collect());
        }
        let cursor = connection["pageInfo"]["endCursor"]
            .as_str()
            .filter(|cursor| !cursor.is_empty())
            .ok_or_else(|| Error::remote("RBAC binding pagination cursor is unavailable"))?;
        check(
            after.as_deref() != Some(cursor),
            "RBAC binding pagination did not advance",
        )?;
        after = Some(cursor.to_owned());
    }
    Err(Error::usage("RBAC binding list exceeds pagination bound"))
}

fn mutate_rbac_resource(
    client: &graphql::Client,
    namespace: &str,
    resource: &bundle::V2Resource,
    spec: &Value,
) -> Result<()> {
    let (mutation, field, input_type) = if resource.kind == "Role" {
        ("createRole", "role", "CreateRoleInput")
    } else {
        ("createRoleBinding", "roleBinding", "CreateRoleBindingInput")
    };
    let input = json!({
        "apiVersion":bundle::V2_RBAC_API,
        "kind":resource.kind,
        "metadata":{"name":resource.name,"namespace":namespace},
        "spec":spec
    });
    let query = format!(
        "mutation SeedCreate($input:{input_type}! ){{{mutation}(input:$input){{{field}{{apiVersion kind metadata{{name namespace uid resourceVersion}}}}}}}}"
    );
    let request = graphql::validate(json!({"query":query,"variables":{"input":input}}))?;
    let reply = client.execute(&request)?;
    if let Some(mut error) = reply.error {
        if graphql::definite_mutation_rejection(&reply.body) {
            error.submission = None;
        }
        return Err(error);
    }
    if !reply.body["data"][mutation][field].is_object() {
        return Err(Error::remote("RBAC mutation returned no created resource").uncertain());
    }
    Ok(())
}

fn rbac_progress(receipt: &RbacReceipt, attestation: &Value) -> Value {
    json!({
        "groupAttestation":attestation,
        "preexistingMatchingBindings":receipt.preexisting_bindings,
        "resourceStatuses":receipt.statuses,
        "roleActivationWarning":"Role creation is not atomic with unresolved RoleBindings; concurrent bindings may begin matching.",
        "admission":"not-verified",
        "readiness":"not-verified"
    })
}

struct RbacExecution<'a> {
    client: &'a graphql::Client,
    namespace: &'a str,
    requested: &'a Path,
    resume: bool,
    package: &'a bundle::V2Package,
    manifest_digest: Option<&'a str>,
    attestation: Value,
    identity: Value,
}

fn execute_v2_rbac(
    cli: &Cli,
    effective: &Effective,
    args: &SeedArgs,
    package: &bundle::V2Package,
    manifest_digest: Option<&str>,
    attestation: Value,
) -> Result<Value> {
    let namespace = effective.namespace()?;
    let account = effective
        .context
        .accounts
        .get(&effective.context.account)
        .ok_or_else(|| Error::auth("Selected GraphQL account is unavailable"))?;
    let client = graphql::Client::for_seed(
        &effective.context.endpoint,
        credentials::token(cli, effective)?,
        cli.timeout(),
    )?;
    let requested = args
        .state_dir
        .as_deref()
        .ok_or_else(|| Error::usage("Select --state-dir"))?;
    execute_v2_rbac_with_client(RbacExecution {
        client: &client,
        namespace,
        requested,
        resume: args.resume,
        package,
        manifest_digest,
        attestation,
        identity: json!({
            "endpoint":effective.context.endpoint,
            "account":effective.context.account,
            "issuer":account.issuer,
            "contractProfile":effective.context.contract_profile
        }),
    })
}

fn execute_v2_rbac_with_client(execution: RbacExecution<'_>) -> Result<Value> {
    let RbacExecution {
        client,
        namespace,
        requested,
        resume,
        package,
        manifest_digest,
        attestation,
        identity,
    } = execution;
    let resources = package
        .resources
        .iter()
        .filter(|resource| resource.kind == "Role" || resource.kind == "RoleBinding")
        .collect::<Vec<_>>();
    check(!resources.is_empty(), "v2 package has no RBAC resources")?;
    let scope = json!({
        "target":identity,
        "namespace":namespace,
        "archiveDigest":package.archive_digest,
        "manifestDigest":manifest_digest,
        "dataset":package.dataset,
        "version":package.version,
        "selection":package.selection,
        "groups":attestation["acknowledgedGroups"],
        "resources":resources.iter().map(|resource|json!({
            "path":resource.path,
            "kind":resource.kind,
            "name":resource.name,
            "sha256":resource.sha256,
            "dependencies":resource.depends_on
        })).collect::<Vec<_>>()
    });
    check(
        requested.is_absolute(),
        "seed state directory must be absolute",
    )?;
    let parent = requested
        .parent()
        .ok_or_else(|| Error::usage("Invalid seed state directory"))?;
    let base = local(parent.canonicalize())?.join(
        requested
            .file_name()
            .ok_or_else(|| Error::usage("Invalid seed state directory"))?,
    );
    let directory = base.join("rbac-v2");
    let _lock = lock(&directory)?;
    let path = directory.join("receipt.json");
    let existing = receipt_exists(&directory)?;
    let mut receipt: RbacReceipt = if existing {
        if !resume {
            return Err(conflict(
                "RBAC seed receipt already exists; use --resume with identical inputs",
            ));
        }
        let record: RbacReceipt = serde_json::from_value(input::json(&input::protected(&path)?)?)
            .map_err(|_| conflict("Invalid RBAC seed receipt"))?;
        check(
            record.version == 1 && record.scope == scope,
            "RBAC resume target/artifact/group acknowledgements changed",
        )?;
        record
    } else {
        if resume {
            return Err(Error::usage("No RBAC seed receipt to resume"));
        }
        RbacReceipt {
            version: 1,
            scope,
            statuses: resources
                .iter()
                .map(|resource| (resource.path.clone(), "pending".to_owned()))
                .collect(),
            preexisting_bindings: BTreeMap::new(),
        }
    };

    if !existing {
        for resource in &resources {
            if resource.kind == "Role" {
                let bindings = preexisting_role_bindings(client, namespace, &resource.name)?;
                receipt
                    .preexisting_bindings
                    .insert(resource.name.clone(), bindings);
            }
        }
        save_rbac_receipt(&directory, &receipt)?;
    }

    let submit = (|| -> Result<()> {
        for resource in resources {
            let expected_spec = rbac_expected_spec(package, resource)?;
            let status = receipt
                .statuses
                .get(&resource.path)
                .cloned()
                .unwrap_or_default();
            let current = rbac_resource_query(client, namespace, resource)?;
            if let Some(current) = current {
                if !rbac_resource_matches(&current, resource, namespace, &expected_spec) {
                    return Err(conflict(
                    "An RBAC resource with this name exists but differs from the verified package",
                )
                .with_progress(rbac_progress(&receipt, &attestation)));
                }
                if status == "pending" {
                    receipt
                        .statuses
                        .insert(resource.path.clone(), "preexisting-match".into());
                } else {
                    receipt
                        .statuses
                        .insert(resource.path.clone(), "observed-match".into());
                }
                save_rbac_receipt(&directory, &receipt)?;
                continue;
            }
            match status.as_str() {
                "pending" | "rejected" => {}
                "mutation-in-progress" | "transport-accepted" => {
                    let mut error = Error::remote(
                        "RBAC mutation may have succeeded but the public read does not yet show the resource; refusing to retry",
                    );
                    if status == "mutation-in-progress" {
                        error = error.uncertain();
                    }
                    return Err(error.with_progress(rbac_progress(&receipt, &attestation)));
                }
                "preexisting-match" | "observed-match" => {
                    return Err(conflict(
                        "Previously observed RBAC resource disappeared; refusing to recreate it",
                    )
                    .with_progress(rbac_progress(&receipt, &attestation)));
                }
                _ => return Err(conflict("RBAC receipt has an unknown resource state")),
            }
            receipt
                .statuses
                .insert(resource.path.clone(), "mutation-in-progress".into());
            save_rbac_receipt(&directory, &receipt)?;
            if let Err(mut error) =
                mutate_rbac_resource(client, namespace, resource, &expected_spec)
            {
                if error.submission.as_deref() != Some("unknown") {
                    receipt
                        .statuses
                        .insert(resource.path.clone(), "rejected".into());
                    save_rbac_receipt(&directory, &receipt)?;
                }
                error.progress = Some(Box::new(rbac_progress(&receipt, &attestation)));
                return Err(error);
            }
            receipt
                .statuses
                .insert(resource.path.clone(), "transport-accepted".into());
            save_rbac_receipt(&directory, &receipt)?;
            let current = rbac_resource_query(client, namespace, resource)?;
            if !current.as_ref().is_some_and(|current| {
                rbac_resource_matches(current, resource, namespace, &expected_spec)
            }) {
                return Err(Error::remote("RBAC mutation was accepted but matching public readback is not yet available; resume to reconcile without retrying")
                .with_progress(rbac_progress(&receipt, &attestation)));
            }
            receipt
                .statuses
                .insert(resource.path.clone(), "observed-match".into());
            save_rbac_receipt(&directory, &receipt)?;
        }
        Ok(())
    })();
    if let Err(mut error) = submit {
        error
            .progress
            .get_or_insert_with(|| Box::new(rbac_progress(&receipt, &attestation)));
        return Err(error);
    }
    Ok(json!({
        "format":"gitstore.seed/v2",
        "dataset":package.dataset,
        "datasetVersion":package.version,
        "namespace":namespace,
        "groupAttestation":attestation,
        "resources":receipt.statuses,
        "preexistingMatchingBindings":receipt.preexisting_bindings,
        "roleCreationWarning":"Role creation is not atomic with unresolved RoleBindings; concurrent bindings may begin matching.",
        "submission":"server-accepted-and-publicly-observed",
        "admission":"not-verified",
        "readiness":"not-verified"
    }))
}

fn v2_category_package(
    package: &bundle::V2Package,
    manifest_digest: Option<String>,
) -> Result<(Package, String)> {
    let categories = package
        .resources
        .iter()
        .filter(|resource| resource.kind == "CategoryTaxonomy")
        .collect::<Vec<_>>();
    check(
        !categories.is_empty(),
        "v2 package has no category resources",
    )?;
    let mut records = Vec::with_capacity(categories.len());
    let mut expected_metadata = BTreeMap::new();
    let root = bundle::temporary()?;
    let copy_verified = |path: &str, bytes: u64, sha256: &str| -> Result<()> {
        let source = package.root.path().join(path);
        let content = local(fs::read(&source))?;
        check(
            content.len() as u64 == bytes && bundle::hash(&content) == sha256,
            "verified v2 file changed before submission",
        )?;
        let destination = root.path().join(path);
        if let Some(parent) = destination.parent() {
            local(fs::create_dir_all(parent))?;
        }
        local(fs::write(destination, content))?;
        Ok(())
    };
    for resource in categories {
        let content = local(fs::read(package.root.path().join(&resource.path)))?;
        check(
            content.len() as u64 == resource.bytes && bundle::hash(&content) == resource.sha256,
            "verified v2 resource changed before submission",
        )?;
        copy_verified(&resource.path, resource.bytes, &resource.sha256)?;
        let text = std::str::from_utf8(&content)
            .map_err(|_| Error::usage("Verified v2 category is not UTF-8"))?;
        let (frontmatter, _) = bundle::document(text)?;
        let parent = frontmatter["spec"]["parentRef"]["name"]
            .as_str()
            .map(str::to_owned);
        let mut metadata = json!({});
        for field in ["labels", "annotations"] {
            if let Some(value) = frontmatter["metadata"].get(field) {
                metadata[field] = value.clone();
            }
        }
        expected_metadata.insert(resource.name.clone(), metadata);
        records.push(bundle::Record {
            id: frontmatter["metadata"]["annotations"]["taxonomy.shopify.com/id"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            name: resource.name.clone(),
            title: frontmatter["spec"]["title"]
                .as_str()
                .ok_or_else(|| Error::usage("Verified v2 category has no title"))?
                .to_owned(),
            parent,
            path: resource.path.clone(),
            bytes: resource.bytes,
            sha256: resource.sha256.clone(),
        });
    }
    for notice in &package.notices {
        copy_verified(&notice.path, notice.bytes, &notice.sha256)?;
    }
    let dataset = package.dataset.clone();
    Ok((
        Package {
            root,
            records,
            expected_metadata,
            notice_files: package
                .notices
                .iter()
                .map(|notice| notice.path.clone())
                .collect(),
            notice_digests: package
                .notices
                .iter()
                .map(|notice| (notice.path.clone(), (notice.bytes, notice.sha256.clone())))
                .collect(),
            archive_digest: package.archive_digest.clone(),
            manifest_digest,
            selection: package.selection.clone(),
            version: package.version.clone(),
            requirements: package.requirements.clone(),
        },
        dataset,
    ))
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
fn observation_request(
    namespace: &str,
    records: &[bundle::Record],
    include_metadata: bool,
) -> (String, Value) {
    let mut variables = json!({"namespace":namespace});
    let mut params = String::new();
    let mut fields = String::new();
    for (i, record) in records.iter().enumerate() {
        params.push_str(&format!(",$n{i}:String!"));
        variables[format!("n{i}")] = json!(record.name);
        let resource_fields = if include_metadata {
            "apiVersion kind metadata{name namespace uid labels annotations} status{lastAppliedRevision}"
        } else {
            "metadata{name namespace uid revision}"
        };
        fields.push_str(&format!(
            "r{i}:category(by:{{namespacePath:{{namespace:$namespace,name:$n{i}}}}}){{{resource_fields} spec{{title parentRef{{name}}}} body}}"
        ));
    }
    (
        format!("query SeedObserve($namespace:String!{params}){{{fields}}}"),
        variables,
    )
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
        let (query_text, variables) =
            observation_request(namespace, records, !package.expected_metadata.is_empty());
        loop {
            deadline(end)?;
            let reply = client.execute(&graphql::validate(json!({
                "query":query_text,"variables":variables
            }))?)?;
            let value = observation_data(reply, records.len())?;
            let mut pending = false;
            let mut observed = Vec::new();
            for (i, record) in records.iter().enumerate() {
                let resource = &value[format!("r{i}")];
                let uses_last_applied_revision = !package.expected_metadata.is_empty();
                if resource.is_null()
                    || (uses_last_applied_revision && resource["status"].is_null())
                {
                    pending = true;
                    continue;
                }
                let text = local(fs::read_to_string(package.root.path().join(&record.path)))?;
                let (_, body) = bundle::document(&text)?;
                let uid = resource["metadata"]["uid"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| Error::remote("Missing observed seed UID"))?;
                let source_revision = if uses_last_applied_revision {
                    resource["status"]["lastAppliedRevision"].as_str()
                } else {
                    resource["metadata"]["revision"].as_str()
                }
                .filter(|s| !s.is_empty())
                .ok_or_else(|| Error::remote("Missing observed seed source revision"))?;
                let mut differences = [
                    ("source revision", source_revision != revision),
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
                if let Some(expected) = package.expected_metadata.get(&record.name) {
                    if resource["apiVersion"] != "catalog.gitstore.dev/v1beta1" {
                        differences.push("apiVersion");
                    }
                    if resource["kind"] != "CategoryTaxonomy" {
                        differences.push("kind");
                    }
                    for field in ["labels", "annotations"] {
                        if let Some(expected_values) = expected.get(field) {
                            let actual_values = &resource["metadata"][field];
                            let matches = expected_values.as_object().is_some_and(|expected| {
                                expected.is_empty()
                                    || actual_values.as_object().is_some_and(|actual| {
                                        expected
                                            .iter()
                                            .all(|(key, value)| actual.get(key) == Some(value))
                                    })
                            });
                            if !matches {
                                differences.push(field);
                            }
                        }
                    }
                }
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
fn add(
    index: &mut git2::Index,
    repo: &Repository,
    package: &Package,
    path: &str,
    record: Option<&bundle::Record>,
) -> Result<()> {
    let content = local(fs::read(package.root.path().join(path)))?;
    if let Some(record) = record {
        check(
            record.path == path
                && content.len() as u64 == record.bytes
                && bundle::hash(&content) == record.sha256,
            "verified seed resource changed while preparing commit",
        )?;
    }
    if let Some((bytes, digest)) = package.notice_digests.get(path) {
        check(
            content.len() as u64 == *bytes && bundle::hash(&content) == *digest,
            "verified seed notice changed while preparing commit",
        )?;
    }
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
    plan_commits_named(repo, package, args, receipt, end, "Shopify categories")
}

fn plan_commits_named(
    repo: &Repository,
    package: &Package,
    args: &SeedArgs,
    receipt: &mut Receipt,
    end: Instant,
    resource_label: &str,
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
            for notice in &package.notice_files {
                add(&mut index, repo, package, notice, None)?;
            }
        }
        for record in &package.records[batch.start..batch.end] {
            add(&mut index, repo, package, &record.path, Some(record))?;
        }
        let id = g(index.write_tree_to(repo))?;
        let tree = g(repo.find_tree(id))?;
        let parent_commit = parent
            .map(|id| repo.find_commit(id))
            .transpose()
            .map_err(|_| conflict("Missing seed parent object"))?;
        let parents: Vec<_> = parent_commit.iter().collect();
        let message = format!(
            "feat(seed): import {resource_label} {} {} ({}/{})\n\nGitStore-Seed: {}\n",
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
    error.progress = Some(Box::new(json!({
        "phase":operation,
        "observedEnd":observed_end,
        "transportAcceptedEnd":accepted_end,
        "unattemptedStart":unknown_end,
        "unattemptedEnd":total,
        "indexConvention":"zero-based, end-exclusive"
    })));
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
    let acquired = crate::seed_source::acquire(args, end)?;
    if args.dry_run
        && let crate::seed_source::AcquiredPackage::V2 {
            package,
            manifest_digest,
        } = &acquired
    {
        return v2_preview(
            package,
            manifest_digest.as_deref(),
            args.batch_size as usize,
            args.batch_bytes as u64,
            cli.format(),
            &args.attest_group,
        );
    }
    let group_attestation = match &acquired {
        crate::seed_source::AcquiredPackage::V2 { package, .. } => {
            Some(validate_group_attestation(package, &args.attest_group)?)
        }
        crate::seed_source::AcquiredPackage::V1(_) if !args.attest_group.is_empty() => {
            return Err(Error::usage(
                "--attest-group applies only to v2 RBAC bundles",
            ));
        }
        _ => None,
    };
    if let crate::seed_source::AcquiredPackage::V2 {
        package,
        manifest_digest,
    } = &acquired
        && !package
            .resources
            .iter()
            .any(|resource| resource.kind == "CategoryTaxonomy")
    {
        return execute_v2_rbac(
            cli,
            effective,
            args,
            package,
            manifest_digest.as_deref(),
            group_attestation.unwrap_or_else(|| json!({"status":"not-required"})),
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
    let prepared = PreparedTarget {
        effective,
        args,
        namespace,
        repository,
        url,
        branch,
        client,
        target,
        end,
    };
    match acquired {
        crate::seed_source::AcquiredPackage::V1(package) => execute_v1(prepared, package),
        crate::seed_source::AcquiredPackage::V2 {
            package,
            manifest_digest,
        } => {
            let has_rbac = package
                .resources
                .iter()
                .any(|resource| resource.kind == "Role" || resource.kind == "RoleBinding");
            let (category_package, dataset) =
                v2_category_package(&package, manifest_digest.clone())?;
            let category_result = match execute_package(prepared, category_package, Some(dataset)) {
                Ok(result) => result,
                Err(mut error) => {
                    if has_rbac {
                        error.progress = Some(Box::new(json!({
                            "categoryProgress":error.progress.take(),
                            "rbacStatus":"not-started",
                            "groupAttestation":group_attestation
                        })));
                    }
                    return Err(error);
                }
            };
            if has_rbac {
                let attestation = group_attestation
                    .unwrap_or_else(|| json!({"status":"not-required","serverVerified":false}));
                match execute_v2_rbac(
                    cli,
                    effective,
                    args,
                    &package,
                    manifest_digest.as_deref(),
                    attestation.clone(),
                ) {
                    Ok(rbac_result) => Ok(json!({
                        "format":"gitstore.seed/v2",
                        "categorySubmission":category_result,
                        "rbacSubmission":rbac_result,
                        "groupAttestation":attestation
                    })),
                    Err(mut error) => {
                        let rbac_progress = error.progress.take();
                        error.progress = Some(Box::new(json!({
                            "categorySubmission":category_result,
                            "rbacProgress":rbac_progress,
                            "groupAttestation":attestation
                        })));
                        Err(error)
                    }
                }
            } else {
                Ok(category_result)
            }
        }
    }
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
    execute_package(prepared, package, None)
}

fn execute_package(
    prepared: PreparedTarget<'_>,
    package: Package,
    v2_dataset: Option<String>,
) -> Result<Value> {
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
    let mut scope = json!({"endpoint":effective.context.endpoint,"gitURL":url,"namespace":namespace,"repository":repository,"repositoryID":target["id"],"repositoryUID":target["metadata"]["uid"],"ref":branch,
        "profile":effective.context.contract_profile,"account":effective.context.account,"issuer":effective.context.accounts[&effective.context.account].issuer,
        "gitIdentity":effective.context.git_auth.as_ref().map(|a|json!({"mechanism":a.mechanism,"account":a.account,"issuer":a.issuer})),
        "authorName":args.author_name,"authorEmail":args.author_email,"selection":package.selection,"archiveDigest":package.archive_digest,"manifestDigest":package.manifest_digest,
        "batchSize":args.batch_size,"batchBytes":args.batch_bytes});
    if let Some(dataset) = &v2_dataset {
        scope["packageFormat"] = json!("gitstore.seed/v2");
        scope["dataset"] = json!(dataset);
    }
    let scratch = if args.dry_run {
        Some(bundle::temporary()?)
    } else {
        None
    };
    let requested = if let Some(scratch) = &scratch {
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
    let mut summary = json!({"selection":package.selection,"datasetVersion":package.version,"manifestDigest":package.manifest_digest,"archiveDigest":package.archive_digest,"requirements":package.requirements,
        "target":scope,"resources":package.records.len(),"batches":batches,"acceptedBatches":accepted,"admission":"unverified","readiness":"unverified","materialization":"unobserved","writeAuthorization":"enforced-on-push"});
    if let Some(dataset) = &v2_dataset {
        summary["format"] = json!("gitstore.seed/v2");
        summary["dataset"] = json!(dataset);
        summary["targetComparison"] = json!("current branch prefix and namespace checked");
        summary["targetIdentity"] =
            json!("GraphQL repository identity checked; Git endpoint binding not established");
        summary["targetCapability"] =
            json!("operator-selected alpha.12 profile; deployment not independently verified");
        summary["identityBinding"] = json!("not-established");
        summary["permissionReview"] = json!("not-performed");
        summary["deploymentQualification"] = json!("not-independently-verified");
    }
    if args.dry_run {
        let mut value = summary;
        value["submission"] = json!("not-submitted");
        value["dryRun"] = json!(true);
        value["conflicts"] = json!([]);
        return Ok(value);
    }
    if v2_dataset.is_some() {
        plan_commits_named(
            &repo,
            &package,
            args,
            &mut receipt,
            end,
            "verified category resources",
        )?;
    } else {
        plan_commits(&repo, &package, args, &mut receipt, end)?;
    }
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
#[allow(dead_code)]
#[path = "../tests/support/git_http.rs"]
mod git_http_fixture;

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use std::{
        os::unix::fs::PermissionsExt,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        thread::{self, JoinHandle},
    };
    struct GraphqlFixture {
        endpoint: String,
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl GraphqlFixture {
        fn start(remote_path: &Path, expected: BTreeMap<String, Value>) -> Self {
            let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
            let endpoint = format!("http://{}/graphql", server.server_addr());
            let stop = Arc::new(AtomicBool::new(false));
            let thread_stop = stop.clone();
            let remote_path = remote_path.to_owned();
            let thread = thread::spawn(move || {
                while !thread_stop.load(Ordering::Relaxed) {
                    let Some(mut request) = server.recv_timeout(Duration::from_millis(50)).unwrap()
                    else {
                        continue;
                    };
                    let mut body = String::new();
                    request.as_reader().read_to_string(&mut body).unwrap();
                    let request_value: Value = serde_json::from_str(&body).unwrap();
                    let query = request_value["query"].as_str().unwrap_or_default();
                    let repo = Repository::open_bare(&remote_path).unwrap();
                    let head = repo
                        .find_reference("refs/heads/main")
                        .ok()
                        .and_then(|reference| reference.target());
                    let tree = head.and_then(|id| repo.find_commit(id).ok()?.tree().ok());
                    let file_matches = |item: &Value| {
                        tree.as_ref()
                            .and_then(|tree| {
                                let entry =
                                    tree.get_path(Path::new(item["path"].as_str()?)).ok()?;
                                let blob = repo.find_blob(entry.id()).ok()?;
                                let expected = item["gitContent"].as_str()?;
                                Some(blob.content() == expected.as_bytes())
                            })
                            .unwrap_or(false)
                    };
                    let response = if query.contains("SeedNames") {
                        let edges = expected
                            .values()
                            .filter(|item| file_matches(item))
                            .map(|item| json!({"node":{"metadata":{"name":item["name"]}}}))
                            .collect::<Vec<_>>();
                        json!({"data":{"categories":{
                            "edges":edges,
                            "pageInfo":{"hasNextPage":false,"endCursor":null}
                        }}})
                    } else if query.contains("SeedObserve") {
                        let mut data = serde_json::Map::new();
                        for index in 0..10 {
                            let Some(name) =
                                request_value["variables"][format!("n{index}")].as_str()
                            else {
                                break;
                            };
                            let value = expected.get(name).and_then(|item| {
                                if !file_matches(item) {
                                    return None;
                                }
                                let parent =
                                    item["parent"].as_str().map(|parent| json!({"name":parent}));
                                Some(json!({
                                    "apiVersion":"catalog.gitstore.dev/v1beta1",
                                    "kind":"CategoryTaxonomy",
                                    "metadata":{
                                        "name":name,
                                        "namespace":"shop",
                                        "uid":format!("uid-{name}"),
                                        "labels":item["labels"],
                                        "annotations":item["annotations"]
                                    },
                                    "status":{"lastAppliedRevision":format!(
                                        "main@sha1:{}",
                                        head.unwrap()
                                    )},
                                    "spec":{"title":item["title"],"parentRef":parent},
                                    "body":item["body"]
                                }))
                            });
                            data.insert(format!("r{index}"), value.unwrap_or(Value::Null));
                        }
                        json!({"data":data})
                    } else {
                        json!({"errors":[{"message":"unexpected seed query"}]})
                    };
                    request
                        .respond(
                            tiny_http::Response::from_string(response.to_string()).with_header(
                                tiny_http::Header::from_bytes("Content-Type", "application/json")
                                    .unwrap(),
                            ),
                        )
                        .unwrap();
                }
            });
            Self {
                endpoint,
                stop,
                thread: Some(thread),
            }
        }
    }

    impl Drop for GraphqlFixture {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(thread) = self.thread.take() {
                thread.join().unwrap();
            }
        }
    }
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
    fn test_tempdir() -> tempfile::TempDir {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        fs::create_dir_all(&target).unwrap();
        tempfile::Builder::new()
            .prefix("gs-seed-test-")
            .tempdir_in(target)
            .unwrap()
    }
    fn v2_fixture() -> bundle::V2Package {
        let root = test_tempdir();
        let license = b"MIT License\n";
        let first = b"---\napiVersion: catalog.gitstore.dev/v1beta1\nkind: CategoryTaxonomy\nmetadata:\n  name: root\n  labels:\n    tier: root\nspec:\n  title: Root\n---\nRoot";
        let second = b"---\napiVersion: catalog.gitstore.dev/v1beta1\nkind: CategoryTaxonomy\nmetadata:\n  name: child\nspec:\n  title: Child\n  parentRef:\n    name: root\n---\nChild";
        fs::write(root.path().join("resources-root.md"), first).unwrap();
        fs::write(root.path().join("resources-child.md"), second).unwrap();
        fs::write(root.path().join("LICENSE"), license).unwrap();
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
            notices: vec![bundle::V2File {
                path: "LICENSE".into(),
                bytes: license.len() as u64,
                sha256: bundle::hash(license),
            }],
            archive_digest: format!("sha256:{}", "a".repeat(64)),
            dataset: "fixture".into(),
            selection: "example".into(),
            version: "1.0.0".into(),
            requirements: json!({"groups":[]}),
        }
    }
    fn rbac_fixture() -> bundle::V2Package {
        let root = test_tempdir();
        let role_path = "datasets/access/reader.yaml";
        let binding_path = "datasets/access/readers.yaml";
        let role = b"apiVersion: rbac.authorization.gitstore.dev/v1beta1\nkind: Role\nmetadata:\n  name: reader\nspec:\n  rules:\n    - resources: [repositories]\n      verbs: [get]\n";
        let binding = b"apiVersion: rbac.authorization.gitstore.dev/v1beta1\nkind: RoleBinding\nmetadata:\n  name: readers\nspec:\n  roleRef:\n    kind: Role\n    name: reader\n  subjects:\n    - kind: Group\n      name: system:group:readers\n";
        for (path, content) in [
            (role_path, role.as_slice()),
            (binding_path, binding.as_slice()),
        ] {
            let destination = root.path().join(path);
            fs::create_dir_all(destination.parent().unwrap()).unwrap();
            fs::write(destination, content).unwrap();
        }
        bundle::V2Package {
            root,
            resources: vec![
                bundle::V2Resource {
                    api_version: bundle::V2_RBAC_API.into(),
                    kind: "Role".into(),
                    name: "reader".into(),
                    path: role_path.into(),
                    bytes: role.len() as u64,
                    sha256: bundle::hash(role),
                    depends_on: Vec::new(),
                },
                bundle::V2Resource {
                    api_version: bundle::V2_RBAC_API.into(),
                    kind: "RoleBinding".into(),
                    name: "readers".into(),
                    path: binding_path.into(),
                    bytes: binding.len() as u64,
                    sha256: bundle::hash(binding),
                    depends_on: vec![role_path.into()],
                },
            ],
            notices: Vec::new(),
            archive_digest: format!("sha256:{}", "b".repeat(64)),
            dataset: "rbac-fixture".into(),
            selection: "minimal".into(),
            version: "2.0.0".into(),
            requirements: json!({"groups":["system:group:readers"]}),
        }
    }
    #[derive(Clone, Copy)]
    enum RbacRoleScenario {
        RejectedThenAccepted,
        UnknownAndAbsent,
        UnknownAndMatching,
        RejectedThenConflicting,
        RejectedThenForbiddenRead,
    }
    fn role_value(input: &Value, conflicting: bool) -> Value {
        json!({
            "apiVersion":input["apiVersion"],
            "kind":"Role",
            "metadata":{
                "name":input["metadata"]["name"],
                "namespace":input["metadata"]["namespace"],
                "uid":"role-uid",
                "resourceVersion":"1"
            },
            "spec":{"rules":[{
                "resources":if conflicting { json!(["files"]) } else { input["spec"]["rules"][0]["resources"].clone() },
                "verbs":input["spec"]["rules"][0]["verbs"],
                "resourceNames":null,
                "when":null
            }]}
        })
    }
    fn serve_rbac_role_scenario(
        scenario: RbacRoleScenario,
        request_count: usize,
    ) -> (String, JoinHandle<usize>) {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/graphql", server.server_addr());
        let worker = thread::spawn(move || {
            let mut role: Option<Value> = None;
            let mut role_queries = 0;
            let mut mutations = 0;
            for _ in 0..request_count {
                let mut request = server
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap()
                    .expect("expected GraphQL request");
                let mut text = String::new();
                request.as_reader().read_to_string(&mut text).unwrap();
                let envelope: Value = serde_json::from_str(&text).unwrap();
                let operation = envelope["query"].as_str().unwrap();
                let response = if operation.contains("roleBindings(namespace:") {
                    json!({"data":{"roleBindings":{"edges":[],"pageInfo":{"hasNextPage":false,"endCursor":null}}}})
                } else if operation.contains("role(by:") {
                    role_queries += 1;
                    match (scenario, role_queries) {
                        (RbacRoleScenario::RejectedThenConflicting, 2) => {
                            json!({"data":{"role":role_value(
                                &json!({
                                    "apiVersion":bundle::V2_RBAC_API,
                                    "metadata":{"name":"reader","namespace":"shop"},
                                    "spec":{"rules":[{"resources":["repositories"],"verbs":["get"]}]}
                                }),
                                true
                            )}})
                        }
                        (RbacRoleScenario::RejectedThenForbiddenRead, 2) => {
                            json!({"data":{"role":null},"errors":[{"path":["role"],"extensions":{"code":"FORBIDDEN"}}]})
                        }
                        _ => match &role {
                            Some(role) => json!({"data":{"role":role}}),
                            None => {
                                json!({"data":{"role":null},"errors":[{"path":["role"],"extensions":{"code":"NOT_FOUND"}}]})
                            }
                        },
                    }
                } else if operation.contains("createRole") {
                    mutations += 1;
                    let input = &envelope["variables"]["input"];
                    let first_attempt = mutations == 1;
                    let known_rejection = matches!(
                        scenario,
                        RbacRoleScenario::RejectedThenAccepted
                            | RbacRoleScenario::RejectedThenConflicting
                            | RbacRoleScenario::RejectedThenForbiddenRead
                    ) && first_attempt;
                    let uncertain = matches!(
                        scenario,
                        RbacRoleScenario::UnknownAndAbsent | RbacRoleScenario::UnknownAndMatching
                    ) && first_attempt;
                    if uncertain && matches!(scenario, RbacRoleScenario::UnknownAndMatching) {
                        role = Some(role_value(input, false));
                    }
                    if known_rejection {
                        json!({"data":{"createRole":null},"errors":[{"path":["createRole"],"extensions":{"code":"FORBIDDEN"}}]})
                    } else if uncertain {
                        json!({"data":{"createRole":null},"errors":[{"path":["createRole"],"extensions":{"code":"RBAC_COMMIT_OUTCOME_UNKNOWN"}}]})
                    } else {
                        role = Some(role_value(input, false));
                        json!({"data":{"createRole":{"role":role}}})
                    }
                } else {
                    panic!("unexpected RBAC operation: {operation}");
                };
                request
                    .respond(tiny_http::Response::from_string(response.to_string()))
                    .unwrap();
            }
            mutations
        });
        (endpoint, worker)
    }
    fn rbac_test_package() -> bundle::V2Package {
        let mut package = rbac_fixture();
        package.resources.truncate(1);
        package
    }
    fn rbac_test_import(
        client: &graphql::Client,
        endpoint: &str,
        state: &Path,
        package: &bundle::V2Package,
        resume: bool,
    ) -> Result<Value> {
        execute_v2_rbac_with_client(RbacExecution {
            client,
            namespace: "shop",
            requested: state,
            resume,
            package,
            manifest_digest: None,
            attestation: json!({
                "status":"operator-attested-not-server-verified",
                "serverVerified":false,
                "acknowledgedGroups":["system:group:readers"]
            }),
            identity: json!({"endpoint":endpoint,"account":"operator","issuer":"https://issuer.example"}),
        })
    }
    fn run_rbac_role_scenario(
        scenario: RbacRoleScenario,
        request_count: usize,
    ) -> (
        graphql::Client,
        String,
        tempfile::TempDir,
        bundle::V2Package,
        JoinHandle<usize>,
    ) {
        let package = rbac_test_package();
        let state = test_tempdir();
        let (endpoint, worker) = serve_rbac_role_scenario(scenario, request_count);
        let client = graphql::Client::for_seed(
            &endpoint,
            credentials::Secret::new("synthetic".into()).unwrap(),
            Duration::from_secs(20),
        )
        .unwrap();
        (client, endpoint, state, package, worker)
    }
    #[test]
    fn v2_preview_is_bounded_dependency_ordered_and_rechecks_staged_content() {
        let package = v2_fixture();
        let preview = v2_preview(&package, None, 10, 1024, crate::cli::Format::Json, &[]).unwrap();
        assert_eq!(preview["format"], "gitstore.seed/v2");
        assert_eq!(preview["planOnly"], true);
        assert_eq!(preview["submission"], "not-submitted");
        assert_eq!(preview["targetComparison"], "not-performed");
        assert_eq!(preview["previewCompleteness"], "partial-local-only");
        assert_eq!(preview["importSafety"], "not-established");
        assert_eq!(preview["targetIdentity"], "not-checked");
        assert_eq!(preview["identityBinding"], "not-verified");
        assert_eq!(preview["authorization"], "not-reviewed");
        assert_eq!(preview["conflicts"], "not-checked");
        assert_eq!(preview["deploymentQualification"], "not-checked");
        assert_eq!(preview["permissionReview"], "not-performed");
        assert_eq!(preview["groupMembership"], "not-inferred");
        assert_eq!(preview["resourcePlan"].as_array().unwrap().len(), 2);
        assert_eq!(preview["batches"].as_array().unwrap().len(), 2);
        assert_eq!(preview["batches"][0]["start"], 0);
        assert_eq!(preview["batches"][0]["end"], 1);
        assert_eq!(
            preview["batches"][0]["bytes"],
            package.resources[0].bytes + package.notices[0].bytes
        );
        assert_eq!(preview["batches"][1]["start"], 1);
        assert_eq!(preview["batches"][1]["end"], 2);
        let table = v2_preview(&package, None, 10, 1024, crate::cli::Format::Table, &[]).unwrap();
        assert_eq!(table["batchCount"], 2);
        assert!(table.get("resourcePlan").is_none());
        let yaml = v2_preview(&package, None, 10, 1024, crate::cli::Format::Yaml, &[]).unwrap();
        assert_eq!(yaml["resourcePlan"].as_array().unwrap().len(), 2);
        assert!(v2_batches(&package, 10, 1).is_err());
        assert!(v2_batches(&package, 0, 1024).is_err());

        fs::write(
            package.root.path().join("resources-child.md"),
            "changed content",
        )
        .unwrap();
        assert!(
            v2_preview(&package, None, 10, 1024, crate::cli::Format::Json, &[])
                .unwrap_err()
                .message
                .contains("changed during preview")
        );

        let package = v2_fixture();
        fs::write(package.root.path().join("LICENSE"), "changed").unwrap();
        assert!(
            v2_preview(&package, None, 10, 1024, crate::cli::Format::Json, &[])
                .unwrap_err()
                .message
                .contains("notice changed during preview")
        );
    }

    #[test]
    fn v2_category_submission_uses_verified_generic_resources_and_group_acknowledgement_is_exact() {
        let package = v2_fixture();
        let (converted, dataset) = v2_category_package(&package, Some("sha256:manifest".into()))
            .expect("category-only v2 package is supported");
        assert_eq!(dataset, "fixture");
        assert_eq!(converted.records.len(), 2);
        assert_eq!(converted.records[1].parent.as_deref(), Some("root"));
        assert_eq!(
            converted.expected_metadata["root"]["labels"]["tier"],
            "root"
        );
        assert_eq!(
            converted.manifest_digest.as_deref(),
            Some("sha256:manifest")
        );
        assert_eq!(converted.notice_files, vec!["LICENSE"]);
        assert_eq!(converted.notice_digests["LICENSE"].0, 12);

        let mut package = v2_fixture();
        package.requirements["groups"] = json!(["system:group:readers", "system:group:admins"]);
        assert!(validate_group_attestation(&package, &[]).is_err());
        assert!(
            validate_group_attestation(
                &package,
                &["system:group:readers".into(), "system:group:admins".into()]
            )
            .is_ok()
        );
        assert!(
            validate_group_attestation(
                &package,
                &[
                    "system:group:readers".into(),
                    "system:group:admins".into(),
                    "system:group:admins".into()
                ]
            )
            .is_err()
        );
    }

    #[test]
    fn v2_category_commit_plan_preserves_raw_paths_and_resume_prefix() {
        let (package, _) = v2_category_package(&v2_fixture(), None).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let repo = Repository::init_bare(temp.path()).unwrap();
        let mut saved = receipt(&package);
        plan_commits_named(
            &repo,
            &package,
            &args(),
            &mut saved,
            Instant::now() + Duration::from_secs(5),
            "verified category resources",
        )
        .unwrap();
        let first = repo
            .find_commit(Oid::from_str(&saved.commits[0]).unwrap())
            .unwrap();
        assert!(
            first
                .tree()
                .unwrap()
                .get_path(Path::new("resources-root.md"))
                .is_ok()
        );
        assert!(first.tree().unwrap().get_path(Path::new("LICENSE")).is_ok());
        assert_eq!(prefix(&saved, Some(first.id())).unwrap(), 1);
        let planned = saved.commits.clone();
        plan_commits_named(
            &repo,
            &package,
            &args(),
            &mut saved,
            Instant::now() + Duration::from_secs(5),
            "verified category resources",
        )
        .unwrap();
        assert_eq!(saved.commits, planned);
    }

    #[test]
    fn v2_commit_planning_rechecks_license_notice_digest() {
        let (package, _) = v2_category_package(&v2_fixture(), None).unwrap();
        fs::write(package.root.path().join("LICENSE"), "changed").unwrap();
        let temp = tempfile::tempdir().unwrap();
        let repo = Repository::init_bare(temp.path()).unwrap();
        let mut saved = receipt(&package);
        assert!(
            plan_commits_named(
                &repo,
                &package,
                &args(),
                &mut saved,
                Instant::now() + Duration::from_secs(5),
                "verified category resources",
            )
            .unwrap_err()
            .message
            .contains("notice changed")
        );
        assert!(saved.commits.is_empty());
    }

    #[test]
    fn v2_submission_resumes_after_lost_git_reply_without_duplicate_pushes() {
        let sandbox = test_tempdir();
        let remote_path = sandbox.path().join("remote.git");
        let remote_repo = Repository::init_bare(&remote_path).unwrap();
        let git = git_http_fixture::HttpGit::new(&remote_path, git_http_fixture::Auth::Bearer);
        let (package, dataset) =
            v2_category_package(&v2_fixture(), Some("sha256:manifest".into())).unwrap();
        let expected = package
            .records
            .iter()
            .map(|record| {
                let content = fs::read_to_string(package.root.path().join(&record.path)).unwrap();
                let (_, body) = bundle::document(&content).unwrap();
                let metadata = &package.expected_metadata[&record.name];
                (
                    record.name.clone(),
                    json!({
                        "path":record.path,
                        "name":record.name,
                        "title":record.title,
                        "parent":record.parent,
                        "body":body,
                        "gitContent":content,
                        "labels":metadata.get("labels").cloned().unwrap_or_else(|| json!({})),
                        "annotations":metadata.get("annotations").cloned().unwrap_or_else(|| json!({}))
                    }),
                )
            })
            .collect::<BTreeMap<_, _>>();
        let graphql = GraphqlFixture::start(&remote_path, expected);
        let credential_path = sandbox.path().join("git-secret.json");
        fs::write(&credential_path, r#"{"token":"synthetic-git-token"}"#).unwrap();
        fs::set_permissions(&credential_path, fs::Permissions::from_mode(0o600)).unwrap();
        let config_path = sandbox.path().join("config.toml");
        fs::write(
            &config_path,
            format!(
                r#"version=1
current_context="one"
[contexts.one]
endpoint="{}"
account="alice"
namespace="shop"
repository="catalog"
ref="main"
allow_loopback_http=true
contract_profile="{}"
git_endpoint="{}"
[contexts.one.accounts.alice]
issuer="test"
[contexts.one.git_auth]
mechanism="bearer"
account="git"
issuer="fixture"
credential_file={:?}
"#,
                graphql.endpoint,
                config::ALPHA12,
                git.endpoint,
                credential_path.to_string_lossy()
            ),
        )
        .unwrap();
        let config_cli = Cli::parse_from(["gs", "context", "show"]);
        let effective = config::load(&config_path)
            .unwrap()
            .effective(&config_cli)
            .unwrap();
        let url = format!("{}/shop/catalog.git", git.endpoint);
        let target = json!({"id":"catalog-id","metadata":{"uid":"catalog-uid"}});
        let namespace = "shop";
        let repository = "catalog";
        let run = |resume: bool| {
            let state_dir = sandbox.path().join("state");
            let mut argv = vec![
                "gs".to_owned(),
                "seed".to_owned(),
                "--state-dir".to_owned(),
                state_dir.to_string_lossy().into_owned(),
                "--author-name".to_owned(),
                "Operator".to_owned(),
                "--author-email".to_owned(),
                "operator@example.test".to_owned(),
            ];
            if resume {
                argv.push("--resume".into());
            }
            let cli = Cli::parse_from(argv);
            let crate::cli::Command::Seed(args) = cli.command else {
                unreachable!()
            };
            execute_package(
                PreparedTarget {
                    effective: &effective,
                    args: &args,
                    namespace,
                    repository,
                    url: url.clone(),
                    branch: "refs/heads/main".into(),
                    client: graphql::Client::anonymous(&graphql.endpoint, Duration::from_secs(30))
                        .unwrap(),
                    target: &target,
                    end: Instant::now() + Duration::from_secs(30),
                },
                v2_category_package(&v2_fixture(), Some("sha256:manifest".into()))
                    .unwrap()
                    .0,
                Some(dataset.clone()),
            )
        };
        *git.mode.lock().unwrap() = git_http_fixture::Mode::LostResponse;
        let lost = run(false).unwrap_err();
        assert_eq!(lost.submission.as_deref(), Some("unknown"));
        assert_eq!(remote_repo.references().unwrap().count(), 1);
        *git.mode.lock().unwrap() = git_http_fixture::Mode::Normal;
        let resumed = run(true).unwrap();
        assert_eq!(resumed["submission"], "accepted");
        assert_eq!(resumed["materialization"], "observed");
        assert_eq!(resumed["acceptedBatches"], 2);
        assert_eq!(resumed["newPushes"], 1);
        assert_eq!(
            git.calls
                .lock()
                .unwrap()
                .iter()
                .filter(|call| call.as_str() == "/prefix/shop/catalog.git/git-receive-pack")
                .count(),
            2
        );
        assert_eq!(
            remote_repo
                .find_reference("refs/heads/main")
                .unwrap()
                .target()
                .unwrap()
                .to_string(),
            resumed["revision"].as_str().unwrap()
        );
    }

    #[test]
    fn observation_selects_revision_field_by_package_contract() {
        let package = bundle::tests::fixture();
        let (query, _) = observation_request("shop", &package.records[..1], false);
        assert!(query.contains("metadata{name namespace uid revision}"));
        assert!(!query.contains("lastAppliedRevision"));
        let (query, _) = observation_request("shop", &package.records[..1], true);
        assert!(query.contains("apiVersion kind metadata"));
        assert!(query.contains("labels annotations"));
        assert!(query.contains("status{lastAppliedRevision}"));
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
    fn rbac_resume_comparison_rejects_semantic_differences() {
        let role = bundle::V2Resource {
            api_version: bundle::V2_RBAC_API.into(),
            kind: "Role".into(),
            name: "reader".into(),
            path: "datasets/access/reader.yaml".into(),
            bytes: 1,
            sha256: "a".repeat(64),
            depends_on: Vec::new(),
        };
        let expected = json!({"rules":[{"resources":["repositories"],"verbs":["get"]}]});
        let current = json!({
            "apiVersion":bundle::V2_RBAC_API,
            "kind":"Role",
            "metadata":{"name":"reader","namespace":"shop"},
            "spec":{"rules":[{"resources":["repositories"],"verbs":["get"],"resourceNames":null,"when":null}]}
        });
        assert!(rbac_resource_matches(&current, &role, "shop", &expected));
        let mut narrower = current.clone();
        narrower["spec"]["rules"][0]["resourceNames"] = json!(["catalog"]);
        assert!(!rbac_resource_matches(&narrower, &role, "shop", &expected));
        assert!(!rbac_resource_matches(&current, &role, "other", &expected));

        let binding = bundle::V2Resource {
            api_version: bundle::V2_RBAC_API.into(),
            kind: "RoleBinding".into(),
            name: "readers".into(),
            path: "datasets/access/readers.yaml".into(),
            bytes: 1,
            sha256: "b".repeat(64),
            depends_on: vec![role.path.clone()],
        };
        let expected = json!({
            "roleRef":{"kind":"ROLE","name":"reader"},
            "subjects":[{"kind":"GROUP","name":"system:group:readers"}]
        });
        let binding_value = json!({
            "apiVersion":bundle::V2_RBAC_API,
            "kind":"RoleBinding",
            "metadata":{"name":"readers","namespace":"shop"},
            "spec":expected
        });
        assert!(rbac_resource_matches(
            &binding_value,
            &binding,
            "shop",
            &expected
        ));
        let mut wrong_subject_kind = binding_value.clone();
        wrong_subject_kind["spec"]["subjects"][0]["kind"] = json!("USER");
        assert!(!rbac_resource_matches(
            &wrong_subject_kind,
            &binding,
            "shop",
            &expected
        ));
    }
    #[test]
    fn rbac_submission_resumes_lost_role_reply_without_duplicate_mutation() {
        let package = rbac_fixture();
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/graphql", server.server_addr());
        let worker = std::thread::spawn(move || {
            let mut role: Option<Value> = None;
            let mut binding: Option<Value> = None;
            let mut writes = Vec::new();
            for index in 0..7 {
                let mut request = server.recv().unwrap();
                let mut text = String::new();
                request.as_reader().read_to_string(&mut text).unwrap();
                let envelope: Value = serde_json::from_str(&text).unwrap();
                let operation = envelope["query"].as_str().unwrap();
                let variables = &envelope["variables"];
                let response = if operation.contains("roleBindings(namespace:") {
                    json!({"data":{"roleBindings":{"edges":[{"node":{"metadata":{"name":"legacy-readers"},"spec":{"roleRef":{"kind":"ROLE","name":"reader"}}}}],"pageInfo":{"hasNextPage":false,"endCursor":null}}}})
                } else if operation.contains("roleBinding(by:") {
                    match &binding {
                        Some(binding) => json!({"data":{"roleBinding":binding}}),
                        None => {
                            json!({"data":{"roleBinding":null},"errors":[{"path":["roleBinding"],"extensions":{"code":"NOT_FOUND"}}]})
                        }
                    }
                } else if operation.contains("role(by:") {
                    match &role {
                        Some(role) => json!({"data":{"role":role}}),
                        None => {
                            json!({"data":{"role":null},"errors":[{"path":["role"],"extensions":{"code":"NOT_FOUND"}}]})
                        }
                    }
                } else if operation.contains("createRoleBinding") {
                    writes.push("RoleBinding");
                    let input = &variables["input"];
                    assert_eq!(input["metadata"]["namespace"], "shop");
                    assert_eq!(input["spec"]["roleRef"]["kind"], "ROLE");
                    assert_eq!(input["spec"]["subjects"][0]["kind"], "GROUP");
                    binding = Some(json!({
                        "apiVersion":input["apiVersion"],
                        "kind":input["kind"],
                        "metadata":{"name":input["metadata"]["name"],"namespace":input["metadata"]["namespace"],"uid":"binding-uid","resourceVersion":"2"},
                        "spec":input["spec"]
                    }));
                    json!({"data":{"createRoleBinding":{"roleBinding":binding}}})
                } else if operation.contains("createRole") {
                    writes.push("Role");
                    let input = &variables["input"];
                    assert_eq!(input["metadata"]["namespace"], "shop");
                    role = Some(json!({
                        "apiVersion":input["apiVersion"],
                        "kind":input["kind"],
                        "metadata":{"name":input["metadata"]["name"],"namespace":input["metadata"]["namespace"],"uid":"role-uid","resourceVersion":"1"},
                        "spec":{"rules":[{"resources":input["spec"]["rules"][0]["resources"],"verbs":input["spec"]["rules"][0]["verbs"],"resourceNames":null,"when":null}]}
                    }));
                    if index == 2 {
                        request.respond(tiny_http::Response::empty(502)).unwrap();
                        continue;
                    }
                    json!({"data":{"createRole":{"role":role}}})
                } else {
                    panic!("unexpected RBAC query {operation}");
                };
                request
                    .respond(tiny_http::Response::from_string(response.to_string()))
                    .unwrap();
            }
            writes
        });
        let client = graphql::Client::for_seed(
            &endpoint,
            credentials::Secret::new("synthetic".into()).unwrap(),
            Duration::from_secs(5),
        )
        .unwrap();
        let state = test_tempdir();
        let attestation = json!({
            "status":"operator-attested-not-server-verified",
            "serverVerified":false,
            "acknowledgedGroups":["system:group:readers"]
        });
        let identity =
            json!({"endpoint":endpoint,"account":"operator","issuer":"https://issuer.example"});
        let error = execute_v2_rbac_with_client(RbacExecution {
            client: &client,
            namespace: "shop",
            requested: state.path(),
            resume: false,
            package: &package,
            manifest_digest: None,
            attestation: attestation.clone(),
            identity: identity.clone(),
        })
        .unwrap_err();
        assert_eq!(error.submission.as_deref(), Some("unknown"), "{error:?}");
        assert_eq!(
            error.progress.as_ref().unwrap()["resourceStatuses"][package.resources[0].path.clone()],
            "mutation-in-progress"
        );

        let result = execute_v2_rbac_with_client(RbacExecution {
            client: &client,
            namespace: "shop",
            requested: state.path(),
            resume: true,
            package: &package,
            manifest_digest: None,
            attestation,
            identity,
        })
        .unwrap();
        assert_eq!(
            result["resources"][package.resources[0].path.clone()],
            "observed-match"
        );
        assert_eq!(
            result["resources"][package.resources[1].path.clone()],
            "observed-match"
        );
        assert_eq!(
            result["preexistingMatchingBindings"]["reader"],
            json!(["legacy-readers"])
        );
        assert!(
            result["roleCreationWarning"]
                .as_str()
                .unwrap()
                .contains("not atomic")
        );
        assert_eq!(worker.join().unwrap(), vec!["Role", "RoleBinding"]);
    }
    #[test]
    fn rbac_known_rejection_retries_after_authoritative_absence_on_resume() {
        let (client, endpoint, state, package, worker) =
            run_rbac_role_scenario(RbacRoleScenario::RejectedThenAccepted, 6);
        let path = &package.resources[0].path;
        let rejected =
            rbac_test_import(&client, &endpoint, state.path(), &package, false).unwrap_err();
        assert_eq!(rejected.code, "CREDENTIAL");
        assert_eq!(rejected.stage, "graphql");
        assert_eq!(rejected.submission, None);
        assert_eq!(
            rejected.progress.as_ref().unwrap()["resourceStatuses"][path],
            "rejected"
        );

        let result = rbac_test_import(&client, &endpoint, state.path(), &package, true).unwrap();
        assert_eq!(result["resources"][path], "observed-match");
        assert_eq!(worker.join().unwrap(), 2);
    }
    #[test]
    fn rbac_uncertain_mutation_with_authoritative_absence_is_never_retried() {
        let (client, endpoint, state, package, worker) =
            run_rbac_role_scenario(RbacRoleScenario::UnknownAndAbsent, 4);
        let path = &package.resources[0].path;
        let unknown =
            rbac_test_import(&client, &endpoint, state.path(), &package, false).unwrap_err();
        assert_eq!(unknown.code, "REMOTE_FAILURE");
        assert_eq!(unknown.submission.as_deref(), Some("unknown"));
        assert_eq!(
            unknown.progress.as_ref().unwrap()["resourceStatuses"][path],
            "mutation-in-progress"
        );

        let still_unknown =
            rbac_test_import(&client, &endpoint, state.path(), &package, true).unwrap_err();
        assert_eq!(still_unknown.submission.as_deref(), Some("unknown"));
        assert_eq!(
            still_unknown.progress.as_ref().unwrap()["resourceStatuses"][path],
            "mutation-in-progress"
        );
        assert_eq!(worker.join().unwrap(), 1);
    }
    #[test]
    fn rbac_uncertain_mutation_reconciles_matching_public_resource_without_retry() {
        let (client, endpoint, state, package, worker) =
            run_rbac_role_scenario(RbacRoleScenario::UnknownAndMatching, 4);
        let path = &package.resources[0].path;
        let unknown =
            rbac_test_import(&client, &endpoint, state.path(), &package, false).unwrap_err();
        assert_eq!(unknown.submission.as_deref(), Some("unknown"));

        let result = rbac_test_import(&client, &endpoint, state.path(), &package, true).unwrap();
        assert_eq!(result["resources"][path], "observed-match");
        assert_eq!(worker.join().unwrap(), 1);
    }
    #[test]
    fn rbac_rejected_mutation_with_conflicting_resource_does_not_retry() {
        let (client, endpoint, state, package, worker) =
            run_rbac_role_scenario(RbacRoleScenario::RejectedThenConflicting, 4);
        let path = &package.resources[0].path;
        let rejected =
            rbac_test_import(&client, &endpoint, state.path(), &package, false).unwrap_err();
        assert_eq!(rejected.submission, None);

        let conflict =
            rbac_test_import(&client, &endpoint, state.path(), &package, true).unwrap_err();
        assert_eq!(conflict.code, "CONFLICT");
        assert_eq!(
            conflict.progress.as_ref().unwrap()["resourceStatuses"][path],
            "rejected"
        );
        assert_eq!(worker.join().unwrap(), 1);
    }
    #[test]
    fn rbac_forbidden_resume_read_is_not_treated_as_authoritative_absence() {
        let (client, endpoint, state, package, worker) =
            run_rbac_role_scenario(RbacRoleScenario::RejectedThenForbiddenRead, 4);
        let path = &package.resources[0].path;
        let rejected =
            rbac_test_import(&client, &endpoint, state.path(), &package, false).unwrap_err();
        assert_eq!(rejected.submission, None);

        let denied =
            rbac_test_import(&client, &endpoint, state.path(), &package, true).unwrap_err();
        assert_eq!(denied.code, "CREDENTIAL");
        let receipt: RbacReceipt = serde_json::from_value(
            input::json(&input::protected(&state.path().join("rbac-v2/receipt.json")).unwrap())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(receipt.statuses[path], "rejected");
        assert_eq!(worker.join().unwrap(), 1);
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

    #[test]
    fn observation_waits_for_v2_public_last_applied_revision() {
        let (package, _) = v2_category_package(&v2_fixture(), None).unwrap();
        let record = &package.records[0];
        let (_, body) =
            bundle::document(&fs::read_to_string(package.root.path().join(&record.path)).unwrap())
                .map(|(frontmatter, body)| (frontmatter, body.to_owned()))
                .unwrap();
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/graphql", server.server_addr());
        let name = record.name.clone();
        let title = record.title.clone();
        let handle = std::thread::spawn(move || {
            for attempt in 0..2 {
                let request = server.recv().unwrap();
                let status = if attempt == 0 {
                    Value::Null
                } else {
                    json!({"lastAppliedRevision":"main@sha1:commit"})
                };
                request
                    .respond(tiny_http::Response::from_string(
                        json!({"data":{"r0":{
                            "apiVersion":"catalog.gitstore.dev/v1beta1",
                            "kind":"CategoryTaxonomy",
                            "metadata":{"name":name,"namespace":"shop","uid":"uid-1","labels":{"tier":"root"}},
                            "status":status,
                            "spec":{"title":title,"parentRef":null},
                            "body":body
                        }}})
                        .to_string(),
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
        let mut uids = BTreeMap::new();
        observe(
            &client,
            "shop",
            &package,
            &batch,
            "main@sha1:commit",
            &mut uids,
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(uids.get(&record.name).map(String::as_str), Some("uid-1"));
        handle.join().unwrap();
    }
}
