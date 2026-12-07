//! Opt-in; the existing integration runner owns the entire disposable stack.
use serde_json::{Value, json};
use std::{
    env, fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

// These hashes are release metadata, not proof of publisher identity. Operators
// must independently authenticate or approve the identities they use.
// Upstream v0.2.0 resolves to 99dc78758964952d3c1b5f8b5caa7ab34dc3a558.
#[test]
#[ignore = "Requires independently obtained v0.2.0 archives; set GITSTORE_SEED_V2_ARCHIVES"]
fn published_v2_archives_verify_against_archive_not_manifest_digests() {
    let root = env::var("GITSTORE_SEED_V2_ARCHIVES").unwrap();
    for (name, selection, archive_digest, manifest_digest, count, version) in [
        (
            "gitstore-categories-0.2.0-starter.tar.gz",
            "starter",
            "fe38f3b74f568421520e26d434f39023bef82946e09c93097fafdbb78371427a",
            "a7bc8853a68f616730422bc1b571046c3f7c589f5e358e60342c784a5569bc3d",
            266,
            "0.2.0",
        ),
        (
            "gitstore-categories-0.2.0-full.tar.gz",
            "full",
            "df74b4dd23e3a0a5d1ce9154c94bc31118d00472f253c1ca5b00d8db9dc75e78",
            "fdfdba42e5aaed8873bfdee84ca795a388d893eb11904735511fd876682ba1f4",
            64292,
            "0.2.0",
        ),
        (
            "gitstore-rbac-0.2.0-demo.tar.gz",
            "starter",
            "dd4e3da88d95b32a22b079cea6e57a7743a7bd789c51879c3e2ea41e1060a94a",
            "2824dfd4bef2432aa0e0a83e74c733811af1f9a56206dabd1dfd3eb684b6f6ce",
            2,
            "0.1.0",
        ),
    ] {
        let archive = Path::new(&root).join(name);
        let deadline = || Instant::now() + Duration::from_secs(300);
        use clap::Parser;
        let archive_path = archive.to_str().unwrap();
        let approved_archive = format!("sha256:{archive_digest}");
        let cli = gs::cli::Cli::parse_from([
            "gs",
            "seed",
            "--dry-run",
            "--offline",
            "--author-name",
            "Operator",
            "--author-email",
            "operator@example.test",
            "--selection",
            selection,
            "--archive",
            archive_path,
            "--expected-archive-digest",
            &approved_archive,
        ]);
        let gs::cli::Command::Seed(args) = cli.command else {
            panic!("expected seed command");
        };
        let acquired = gs::seed_source::acquire(&args, deadline())
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let gs::seed_source::AcquiredPackage::V2 { package, .. } = acquired else {
            panic!("expected v2 package: {name}");
        };
        assert_eq!(package.resources.len(), count, "{name}");
        assert_eq!(package.version, version, "{name}");
        assert_eq!(package.archive_digest, format!("sha256:{archive_digest}"));
        assert!(
            gs::seed_bundle::verify_v2(&archive, manifest_digest, deadline()).is_err(),
            "OCI manifest digest must not authenticate archive {name}"
        );
    }
}

#[test]
#[ignore = "Requires the pinned upstream seed-v2 fixture archive; set GITSTORE_SEED_V2_FIXTURE"]
fn upstream_v2_fixture_is_validated_with_its_archive_identity() {
    use clap::Parser;
    use std::io::Write;

    // Fixture vectors and generator: tests/fixtures/seed-v2/vectors.json and
    // tests/test_seed_v2.py at the commit above. The dataset name and selection
    // are intentionally not any of the published defaults.
    let archive = env::var("GITSTORE_SEED_V2_FIXTURE").unwrap();
    let deadline = || Instant::now() + Duration::from_secs(30);
    let package = gs::seed_bundle::verify_v2(
        Path::new(&archive),
        "b95d6f4733590e3aabbb7c21fb6e295cf00083d2a2c9ed8a2c2798575733e3a6",
        deadline(),
    )
    .unwrap();
    assert_eq!(package.resources.len(), 4);
    assert_eq!(package.dataset, "another-dataset");
    assert_eq!(package.version, "1.2.3");
    assert_eq!(package.selection, "example");
    assert_eq!(package.requirements["groups"], json!(["staff"]));
    let order: Vec<_> = package.resources.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(
        order,
        [
            "resources/catalog/root.md",
            "resources/catalog/child.md",
            "resources/access/role.yaml",
            "resources/access/binding.yaml",
        ]
    );
    assert_eq!(
        package.resources[1].depends_on,
        ["resources/catalog/root.md"]
    );
    assert_eq!(
        package.resources[3].depends_on,
        ["resources/access/role.yaml"]
    );
    let cli = gs::cli::Cli::parse_from([
        "gs",
        "seed",
        "--dry-run",
        "--offline",
        "--author-name",
        "Operator",
        "--author-email",
        "operator@example.test",
        "--archive",
        &archive,
        "--expected-archive-digest",
        "sha256:b95d6f4733590e3aabbb7c21fb6e295cf00083d2a2c9ed8a2c2798575733e3a6",
    ]);
    let gs::cli::Command::Seed(args) = cli.command else {
        panic!("expected seed command");
    };
    let acquired = gs::seed_source::acquire(&args, deadline()).unwrap();
    let gs::seed_source::AcquiredPackage::V2 {
        package,
        manifest_digest,
    } = acquired
    else {
        panic!("expected v2 package");
    };
    assert_eq!(package.dataset, "another-dataset");
    assert_eq!(package.selection, "example");
    assert!(manifest_digest.is_none());
    assert!(
        gs::seed_bundle::verify_v2(
            Path::new(&archive),
            "430f017b997bdbdf038750a9ce547f5536e20d9d2a426f00eaf57dce91a5887b",
            deadline(),
        )
        .is_err()
    );
    let mut bytes = fs::read(&archive).unwrap();
    let index = bytes.len() / 2;
    bytes[index] ^= 1;
    let mut tampered = tempfile::NamedTempFile::new_in(".").unwrap();
    tampered.write_all(&bytes).unwrap();
    assert!(
        gs::seed_bundle::verify_v2(tampered.path(), &gs::seed_bundle::hash(&bytes), deadline())
            .is_err(),
        "an approved digest alone must not make a corrupt archive valid"
    );
}

#[test]
#[ignore = "Requires the generated GitStore data fixture; set GITSTORE_SEED_V2_GROUP_FIXTURE and GITSTORE_SEED_V2_GROUP_FIXTURE_ARCHIVE_SHA256"]
fn future_data_v2_group_contract_bundle_is_consumable() {
    use clap::Parser;

    let archive = env::var("GITSTORE_SEED_V2_GROUP_FIXTURE").unwrap();
    let digest = env::var("GITSTORE_SEED_V2_GROUP_FIXTURE_ARCHIVE_SHA256").unwrap();
    let expected_archive_digest = format!("sha256:{digest}");
    let cli = gs::cli::Cli::parse_from([
        "gs",
        "seed",
        "--author-name",
        "Operator",
        "--author-email",
        "operator@example.test",
        "--state-dir",
        "target/future-group-state",
        "--archive",
        &archive,
        "--expected-archive-digest",
        &expected_archive_digest,
    ]);
    let gs::cli::Command::Seed(args) = cli.command else {
        panic!("expected seed command");
    };
    let acquired =
        gs::seed_source::acquire(&args, Instant::now() + Duration::from_secs(30)).unwrap();
    let gs::seed_source::AcquiredPackage::V2 { package, .. } = acquired else {
        panic!("expected v2 package");
    };
    assert_eq!(package.version, "0.2.0");
    assert_eq!(
        package.requirements["groups"],
        json!(["system:group:demo-readers"])
    );
}

fn invoke(config: &Path, credential: &Path, directory: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_gs"));
    command
        .env_clear()
        .env("HOME", directory)
        .env("PATH", "/nonexistent")
        .current_dir(directory)
        .args([
            "--config",
            config.to_str().unwrap(),
            "--credential-file",
            credential.to_str().unwrap(),
            "--non-interactive",
            "-o",
            "json",
        ])
        .args(args);
    command
}
fn api(config: &Path, credential: &Path, directory: &Path, query: &str, input: Value) -> Value {
    let path = directory.join("query.json");
    fs::write(
        &path,
        json!({"query":query,"variables":{"input":input}}).to_string(),
    )
    .unwrap();
    let out = invoke(
        config,
        credential,
        directory,
        &["api", "graphql", "--input", path.to_str().unwrap()],
    )
    .output()
    .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
#[test]
#[ignore = "Requires scripts/test-integration.sh --seed and published v0.1.0 archives"]
fn published_starter_dry_run_interrupt_resume_and_exact_rerun() {
    run_starter_case(Some("10"));
}
#[test]
#[ignore = "Requires scripts/test-integration.sh --seed and published v0.1.0 archives"]
fn default_starter_batches_interrupt_resume_and_exact_rerun() {
    run_starter_case(None);
}
fn run_starter_case(batch_size: Option<&str>) {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().canonicalize().unwrap();
    let credential = env::var("GITSTORE_IMAGE_CREDENTIAL").unwrap();
    let credential = Path::new(&credential);
    let config = directory.join("cli.toml");
    let mut cfg = fs::read_to_string(env::var("GITSTORE_IMAGE_CONFIG").unwrap()).unwrap();
    cfg = cfg.replace("gitstore-alpha9-2026-11-05", "gitstore-alpha12-2026-11-26");
    fs::write(&config, &cfg).unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
    let namespace = format!(
        "gs-seed-{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    api(
        &config,
        credential,
        &directory,
        "mutation($input:CreateNamespaceInput!){createNamespace(input:$input){namespace{id}}}",
        json!({"apiVersion":"gitstore.dev/v1beta1","kind":"Namespace","metadata":{"name":namespace},"spec":{"title":"Disposable seed test","tier":"ORGANIZATION"}}),
    );
    // Match the existing harness: observe provisioned storage through public Git.
    let configured_git = env::var("GITSTORE_IMAGE_GIT_URL").unwrap();
    let base = configured_git.rsplit_once("/gs-m1-ci/").unwrap().0;
    let system_url =
        format!("{base}/{namespace}/gitstore-system.git/info/refs?service=git-upload-pack");
    let git_password = fs::read_to_string(env::var("GITSTORE_IMAGE_PASSWORD").unwrap()).unwrap();
    let http = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        let status = http
            .get(&system_url)
            .basic_auth("admin", Some(git_password.trim()))
            .send()
            .unwrap()
            .status();
        if status.is_success() {
            break;
        }
        assert!(
            !matches!(status.as_u16(), 401 | 403),
            "fixture Git credentials were rejected"
        );
        assert!(
            Instant::now() < deadline,
            "namespace system Git repository unavailable: {status}"
        );
        std::thread::sleep(Duration::from_millis(300));
    }
    api(
        &config,
        credential,
        &directory,
        "mutation($input:CreateRepositoryInput!){createRepository(input:$input){repository{id}}}",
        json!({"apiVersion":"gitstore.dev/v1beta1","kind":"Repository","metadata":{"namespace":namespace,"name":"catalog"},"spec":{"defaultBranch":"main","visibility":"PRIVATE","storageClass":"standard"}}),
    );
    let archive_root = env::var("GITSTORE_SEED_ARCHIVES")
        .expect("set GITSTORE_SEED_ARCHIVES to downloaded v0.1.0 release assets");
    let archive = Path::new(&archive_root).join("gitstore-categories-0.1.0-starter.tar.gz");
    let state = directory.join("seed-state");
    let cache = directory.join("seed-cache");
    let mut common = vec![
        "--namespace",
        namespace.as_str(),
        "--repository",
        "catalog",
        "--ref",
        "main",
        "--timeout",
        "180s",
        "seed",
        "--state-dir",
        state.to_str().unwrap(),
        "--author-name",
        "Seed acceptance",
        "--author-email",
        "seed@example.test",
    ];
    if let Some(size) = batch_size {
        common.extend(["--batch-size", size, "--archive", archive.to_str().unwrap()]);
    } else {
        common.extend(["--cache-dir", cache.to_str().unwrap()]);
    }
    // Repository storage becomes available asynchronously. Dry-run is read-only.
    let deadline = Instant::now() + Duration::from_secs(90);
    let plan = loop {
        let out = invoke(&config, credential, &directory, &common)
            .arg("--dry-run")
            .output()
            .unwrap();
        if out.status.success() {
            break serde_json::from_slice::<Value>(&out.stdout).unwrap();
        }
        assert!(
            Instant::now() < deadline,
            "dry-run failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        std::thread::sleep(Duration::from_millis(300));
    };
    assert_eq!(plan["data"]["resources"], 266);
    assert!(!state.exists());
    let mut child = invoke(&config, credential, &directory, &common)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let receipt = state.join("receipt.json");
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        if let Ok(bytes) = fs::read(&receipt)
            && let Ok(value) = serde_json::from_slice::<Value>(&bytes)
            && value["submitted"].as_u64().unwrap_or(0) > 0
        {
            break;
        }
        if let Some(status) = child.try_wait().unwrap() {
            use std::io::Read;
            let mut diagnostic = String::new();
            child
                .stderr
                .take()
                .unwrap()
                .read_to_string(&mut diagnostic)
                .unwrap();
            panic!("seed exited before first receipt checkpoint ({status}): {diagnostic}");
        }
        assert!(
            Instant::now() < deadline,
            "seed did not checkpoint acceptance"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = child.kill();
    let _ = child.wait();
    let mut resume_command = invoke(&config, credential, &directory, &common);
    if batch_size.is_none() {
        resume_command.arg("--offline");
    }
    let resumed = resume_command.arg("--resume").output().unwrap();
    assert!(
        resumed.status.success(),
        "{}",
        String::from_utf8_lossy(&resumed.stderr)
    );
    let result: Value = serde_json::from_slice(&resumed.stdout).unwrap();
    assert_eq!(result["data"]["submission"], "accepted");
    assert_eq!(result["data"]["materialization"], "observed");
    assert_eq!(result["data"]["admission"], "unverified");
    assert_eq!(result["data"]["readiness"], "unverified");
    let mut again_command = invoke(&config, credential, &directory, &common);
    if batch_size.is_none() {
        again_command.arg("--offline");
    }
    let again = again_command.arg("--resume").output().unwrap();
    assert!(
        again.status.success(),
        "{}",
        String::from_utf8_lossy(&again.stderr)
    );
    let repeated: Value = serde_json::from_slice(&again.stdout).unwrap();
    assert_eq!(repeated["data"]["newPushes"], 0);
    assert_eq!(repeated["data"]["revision"], result["data"]["revision"]);
    println!(
        "PASS: published starter, multiple bounded pushes, process interruption, resume, and zero-push rerun; terminal admission/readiness unverified"
    );
}
