#[test]
fn parse_example_manifest() {
    let manifest: quarry::Manifest =
        toml::from_str(include_str!("../Quarry.toml")).expect("parse");
    assert_eq!(manifest.project.quarry_dir, ".quarry");
    assert_eq!(manifest.project.patches_dir, "patches");
}
