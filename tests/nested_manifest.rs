use std::{fs, process::Command};

use git2::Repository;
use tempfile::tempdir;

fn init_upstream(dir: &std::path::Path, content: &str) -> String {
    let repo = Repository::init(dir).unwrap();
    fs::write(dir.join("README.md"), content).unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(std::path::Path::new("README.md")).unwrap();
    index.write().unwrap();
    let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
    let sig = git2::Signature::new(
        "Quarry Test",
        "quarry@test.local",
        &git2::Time::new(1_700_000_000, 0),
    )
    .unwrap();
    repo.commit(Some("HEAD"), &sig, &sig, "init", &tree, &[])
        .unwrap()
        .to_string()
}

#[test]
fn nested_manifest_sync() {
    let tmp = tempdir().unwrap();
    let parent_url_dir = tmp.path().join("parent-up");
    let child_url_dir = tmp.path().join("child-up");
    let root = tmp.path().join("project");
    fs::create_dir_all(&root).unwrap();

    let parent_sha = init_upstream(&parent_url_dir, "parent\n");
    let child_sha = init_upstream(&child_url_dir, "child\n");

    let parent_url = parent_url_dir.to_str().unwrap();
    let child_url = child_url_dir.to_str().unwrap();

    fs::write(
        root.join("Quarry.toml"),
        format!(
            r#"
[project]
name = "nested-test"

[dependencies.parent]
source = "git+{parent_url}"
rev = "{parent_sha}"
"#
        ),
    )
    .unwrap();

    let bin = env!("CARGO_BIN_EXE_quarry");
    assert!(Command::new(bin)
        .current_dir(&root)
        .args(["sync", "parent"])
        .status()
        .unwrap()
        .success());

    fs::write(
        root.join(".quarry/deps/parent/Quarry.toml"),
        format!(
            r#"
[project]
name = "parent"

[dependencies.child]
source = "git+{child_url}"
rev = "{child_sha}"
"#
        ),
    )
    .unwrap();

    assert!(Command::new(bin)
        .current_dir(&root)
        .args(["sync"])
        .status()
        .unwrap()
        .success());

    assert!(root
        .join(".quarry/deps/parent/deps/child/README.md")
        .is_file());
}

#[test]
fn init_creates_layout() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("newproj");
    fs::create_dir_all(&root).unwrap();

    let bin = env!("CARGO_BIN_EXE_quarry");
    assert!(Command::new(bin)
        .current_dir(&root)
        .args(["init", "--name", "demo"])
        .status()
        .unwrap()
        .success());

    assert!(root.join("Quarry.toml").is_file());
    assert!(root.join("patches").is_dir());
    let gitignore = fs::read_to_string(root.join(".gitignore")).unwrap();
    assert!(gitignore.contains(".quarry/"));
}
