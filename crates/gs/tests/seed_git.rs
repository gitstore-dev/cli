#[path = "support/git_http.rs"]
#[allow(dead_code)]
mod git_http;
mod support;
use clap::Parser;
use git_http::{Auth, HttpGit, Mode};
use gs::{cli::Cli, config, git::seed};
use std::{sync::atomic::Ordering, time::Duration};

#[test]
fn seed_transport_reconciles_accepted_lost_reply_and_rejects_foreign_ref() {
    let harness = support::Harness::new();
    let remote_path = harness.dir.path().join("remote.git");
    let remote = git2::Repository::init_bare(&remote_path).unwrap();
    let http = HttpGit::new(&remote_path, Auth::Bearer);
    let secret = harness.write("git-secret", r#"{"token":"synthetic-git-token"}"#);
    harness.write(
        "config.toml",
        &format!(
            r#"version=1
current_context="one"
[contexts.one]
endpoint="http://127.0.0.1:1/graphql"
account="alice"
namespace="shop"
allow_loopback_http=true
contract_profile="gitstore-alpha12-2026-11-26"
git_endpoint="{}"
[contexts.one.accounts.alice]
issuer="test"
[contexts.one.git_auth]
mechanism="bearer"
account="git"
issuer="fixture"
credential_file='{}'
"#,
            http.endpoint,
            secret.display()
        ),
    );
    let cli = Cli::parse_from(["gs", "context", "show"]);
    let effective = config::load(&harness.config())
        .unwrap()
        .effective(&cli)
        .unwrap();
    let url = format!("{}/shop/catalog.git", http.endpoint);
    let local = git_http::seed(&harness.dir.path().join("local"));
    let first = git_http::commit(&local, "first\n");
    assert_eq!(
        seed::fetch(
            &local,
            &effective,
            &url,
            "refs/heads/main",
            Duration::from_secs(5)
        )
        .unwrap(),
        None
    );
    *http.mode.lock().unwrap() = Mode::LostResponse;
    let error = seed::push(
        &local,
        &effective,
        &url,
        "refs/heads/main",
        None,
        first,
        Duration::from_secs(5),
    )
    .unwrap_err();
    assert_eq!(error.submission.as_deref(), Some("unknown"));
    assert_eq!(error.revision, Some(first.to_string()));
    *http.mode.lock().unwrap() = Mode::Normal;
    assert_eq!(
        seed::fetch(
            &local,
            &effective,
            &url,
            "refs/heads/main",
            Duration::from_secs(5)
        )
        .unwrap(),
        Some(first)
    );
    assert_eq!(remote.refname_to_id("refs/heads/main").unwrap(), first);
    let second = git_http::commit(&local, "second\n");
    http.reject_push.store(true, Ordering::Relaxed);
    assert!(
        seed::push(
            &local,
            &effective,
            &url,
            "refs/heads/main",
            Some(first),
            second,
            Duration::from_secs(5)
        )
        .is_err()
    );
    assert_eq!(remote.refname_to_id("refs/heads/main").unwrap(), first);
    http.reject_push.store(false, Ordering::Relaxed);
    seed::push(
        &local,
        &effective,
        &url,
        "refs/heads/main",
        Some(first),
        second,
        Duration::from_secs(5),
    )
    .unwrap();
    assert_eq!(
        seed::push(
            &local,
            &effective,
            &url,
            "refs/heads/main",
            Some(first),
            second,
            Duration::from_secs(5)
        )
        .unwrap_err()
        .exit,
        5
    );
}
