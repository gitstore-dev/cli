mod support;
use support::*;

#[test]
fn seed_defaults_to_v2_and_accepts_explicit_v1_package_or_archive() {
    use clap::Parser;

    let default = gs::cli::Cli::parse_from([
        "gs",
        "seed",
        "--dry-run",
        "--author-name",
        "Operator",
        "--author-email",
        "operator@example.test",
    ]);
    let gs::cli::Command::Seed(default) = default.command else {
        panic!()
    };
    assert_eq!(default.package, None);
    assert_eq!(default.selection, "starter");

    let full = gs::cli::Cli::parse_from([
        "gs",
        "seed",
        "--selection",
        "full",
        "--dry-run",
        "--author-name",
        "Operator",
        "--author-email",
        "operator@example.test",
    ]);
    let gs::cli::Command::Seed(full) = full.command else {
        panic!()
    };
    assert_eq!(full.package, None);
    assert_eq!(full.selection, "full");

    let legacy = gs::cli::Cli::parse_from([
        "gs",
        "seed",
        "--package",
        "ghcr.io/gitstore-dev/data:0.1.0-full",
        "--selection",
        "full",
        "--dry-run",
        "--author-name",
        "Operator",
        "--author-email",
        "operator@example.test",
    ]);
    let gs::cli::Command::Seed(legacy) = legacy.command else {
        panic!()
    };
    assert_eq!(
        legacy.package.as_deref(),
        Some("ghcr.io/gitstore-dev/data:0.1.0-full")
    );
    assert_eq!(legacy.selection, "full");

    let archive = gs::cli::Cli::parse_from([
        "gs",
        "seed",
        "--archive",
        "legacy-seed.tar.gz",
        "--selection",
        "full",
        "--dry-run",
        "--author-name",
        "Operator",
        "--author-email",
        "operator@example.test",
    ]);
    let gs::cli::Command::Seed(archive) = archive.command else {
        panic!()
    };
    assert_eq!(
        archive.archive.as_deref(),
        Some(std::path::Path::new("legacy-seed.tar.gz"))
    );
    assert_eq!(archive.selection, "full");
}

#[test]
fn seed_accepts_repeatable_exact_group_attestations() {
    use clap::Parser;
    let cli = gs::cli::Cli::parse_from([
        "gs",
        "seed",
        "--state-dir",
        "/seed-state",
        "--attest-group",
        "system:group:readers",
        "--attest-group",
        "system:staff",
    ]);
    let gs::cli::Command::Seed(args) = cli.command else {
        panic!()
    };
    assert_eq!(args.attest_group, ["system:group:readers", "system:staff"]);
}

#[test]
fn seed_defaults_and_unsupported_waits_fail_before_credentials_or_network() {
    use clap::Parser;
    let cli = gs::cli::Cli::parse_from([
        "gs",
        "seed",
        "--dry-run",
        "--author-name",
        "Operator",
        "--author-email",
        "operator@example.test",
    ]);
    let gs::cli::Command::Seed(args) = cli.command else {
        panic!()
    };
    assert_eq!(args.selection, "starter");
    let h = Harness::new();
    for mode in ["admission", "ready"] {
        let out = h.run(&[
            "--wait",
            mode,
            "seed",
            "--dry-run",
            "--author-name",
            "Operator",
            "--author-email",
            "operator@example.test",
            "-o",
            "json",
        ]);
        assert_eq!(out.status.code(), Some(6));
        assert!(stderr(&out).contains("UNSUPPORTED"));
        assert!(stdout(&out).is_empty());
    }
    let missing = h.run(&["seed", "--dry-run"]);
    assert_eq!(missing.status.code(), Some(2));
    let v2_dry_run = h.run(&[
        "seed",
        "--dry-run",
        "--author-name",
        "Operator",
        "--author-email",
        "operator@example.test",
        "-o",
        "json",
    ]);
    assert_ne!(v2_dry_run.status.code(), Some(6));
    assert!(!stderr(&v2_dry_run).contains("v2 seed dry-run is unsupported"));
    assert!(stdout(&v2_dry_run).is_empty());

    h.configure("https://example.test/graphql");
    let old = h.run(&[
        "seed",
        "--package",
        "ghcr.io/gitstore-dev/data:0.1.0-starter",
        "--dry-run",
        "--author-name",
        "Operator",
        "--author-email",
        "operator@example.test",
    ]);
    assert_eq!(old.status.code(), Some(6));
    assert!(stderr(&old).contains("alpha.12"));
}
