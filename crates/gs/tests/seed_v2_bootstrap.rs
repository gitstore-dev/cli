use git2::{Repository, RepositoryInitOptions};
use std::{
    env,
    path::{Path, PathBuf},
};

struct RemoveDirectoryOnDrop(PathBuf);

impl Drop for RemoveDirectoryOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "Requires scripts/test-integration.sh"]
fn initializes_empty_system_repository_with_public_git() {
    let namespace = env::var("GITSTORE_SEED_V2_NAMESPACE").unwrap();
    assert!(
        namespace
            .chars()
            .all(|character| character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || character == '-'),
        "Expected a generated namespace identifier"
    );
    let git_base = env::var("GITSTORE_SEED_V2_GIT_BASE").unwrap();
    let url = format!("{git_base}/{namespace}/gitstore-system.git");
    let token = std::fs::read_to_string(env::var("GITSTORE_IMAGE_CREDENTIAL").unwrap()).unwrap();

    let repo_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("seed-v2-system-{namespace}"));
    assert!(
        !repo_path.exists(),
        "Refusing to overwrite an existing test repository"
    );
    let _cleanup = RemoveDirectoryOnDrop(repo_path.clone());
    std::fs::create_dir_all(repo_path.parent().unwrap()).unwrap();
    let mut init = RepositoryInitOptions::new();
    init.initial_head("main").external_template(false);
    let repository = Repository::init_opts(&repo_path, &init).unwrap();
    let tree_oid = repository.treebuilder(None).unwrap().write().unwrap();
    let tree = repository.find_tree(tree_oid).unwrap();
    let signature =
        git2::Signature::now("Synthetic seed operator", "seed-operator@example.invalid").unwrap();
    repository
        .commit(
            Some("HEAD"),
            &signature,
            &signature,
            "Initialize system repository",
            &tree,
            &[],
        )
        .unwrap();

    let mut remote = repository.remote_anonymous(&url).unwrap();
    let header = format!("Authorization: Bearer {}", token.trim());
    let mut callbacks = git2::RemoteCallbacks::new();
    callbacks.push_update_reference(|_, status| {
        assert!(
            status.is_none(),
            "System repository initialization push rejected"
        );
        Ok(())
    });
    let mut options = git2::PushOptions::new();
    options
        .custom_headers(&[&header])
        .remote_callbacks(callbacks);
    remote
        .push(&["refs/heads/main:refs/heads/main"], Some(&mut options))
        .unwrap();
}
