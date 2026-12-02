//! Opt-in; the existing integration runner owns the entire disposable stack.
use serde_json::{Value, json};
use std::{
    env, fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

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
