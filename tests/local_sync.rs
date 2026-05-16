use std::{fs, process::Command};

use git2::Repository;
use tempfile::tempdir;

fn init_upstream(dir: &std::path::Path, content: &str) -> String {
    let repo = Repository::init(dir).unwrap();
    let file = dir.join("README.md");
    fs::write(&file, content).unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(std::path::Path::new("README.md")).unwrap();
    index.write().unwrap();
    let tree_id = index.write_tree().unwrap();
    let tree = repo.find_tree(tree_id).unwrap();
    let sig = git2::Signature::new(
        "Quarry Test",
        "quarry@test.local",
        &git2::Time::new(1_700_000_000, 0),
    )
    .unwrap();
    let oid = repo
        .commit(Some("HEAD"), &sig, &sig, "init", &tree, &[])
        .unwrap();
    oid.to_string()
}

#[test]
fn sync_and_patch_local_repo() {
    let tmp = tempdir().unwrap();
    let upstream = tmp.path().join("upstream");
    let root = tmp.path().join("project");
    fs::create_dir_all(&root).unwrap();

    let sha = init_upstream(&upstream, "hello\n");
    let url = upstream.to_str().unwrap();

    fs::write(
        root.join("Quarry.toml"),
        format!(
            r#"
[project]
name = "test"

[dependencies.demo]
source = "git+{url}"
rev = "{sha}"
"#
        ),
    )
    .unwrap();

    let bin = env!("CARGO_BIN_EXE_quarry");
    assert!(Command::new(bin)
        .current_dir(&root)
        .args(["sync"])
        .status()
        .unwrap()
        .success());

    let dep = root.join(".quarry/deps/demo/README.md");
    fs::write(&dep, "hello\npatched\n").unwrap();

    assert!(Command::new(bin)
        .current_dir(&root)
        .args(["patch", "demo"])
        .status()
        .unwrap()
        .success());

    let patch = root.join("patches/demo/changes.patch");
    assert!(patch.is_file());

    assert!(Command::new(bin)
        .current_dir(&root)
        .args(["clean"])
        .status()
        .unwrap()
        .success());

    assert!(Command::new(bin)
        .current_dir(&root)
        .args(["sync"])
        .status()
        .unwrap()
        .success());

    let content =
        fs::read_to_string(root.join(".quarry/deps/demo/README.md")).unwrap();
    assert!(content.contains("patched"));

    assert!(Command::new(bin)
        .current_dir(&root)
        .args(["verify"])
        .status()
        .unwrap()
        .success());
}
