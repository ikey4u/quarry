use std::{fs, process::Command};

use tar::{Builder, Header};
use tempfile::tempdir;

#[test]
fn sync_tarball_archive() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("project");
    let tarball = tmp.path().join("lib.tar");
    let file = fs::File::create(&tarball).unwrap();
    let mut ar = Builder::new(file);
    let mut header = Header::new_gnu();
    let data = b"from archive\n";
    header.set_path("hello.txt").unwrap();
    header.set_size(data.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    ar.append_data(&mut header, "hello.txt", &data[..]).unwrap();
    ar.finish().unwrap();

    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("Quarry.toml"),
        format!(
            r#"
[project]
name = "archive-test"

[dependencies.lib]
source = "{}"
rev = "1.0"
"#,
            tarball.display()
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

    let hello = root.join(".quarry/deps/lib/hello.txt");
    assert!(hello.is_file());
    assert!(fs::read_to_string(hello).unwrap().contains("from archive"));
}
