mod support;
use support::*;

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
    h.configure("https://example.test/graphql");
    let old = h.run(&[
        "seed",
        "--dry-run",
        "--author-name",
        "Operator",
        "--author-email",
        "operator@example.test",
    ]);
    assert_eq!(old.status.code(), Some(6));
    assert!(stderr(&old).contains("alpha.12"));
}
