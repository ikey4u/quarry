use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::config::{validate_dep_id, validate_dep_name, Dependency, Manifest};

/// A dependency in the tree, e.g. `libfoo` or `libfoo/baz`.
#[derive(Debug, Clone)]
pub struct ResolvedDep {
    pub id: String,
    pub manifest_path: PathBuf,
    pub dest: PathBuf,
    pub dep: Dependency,
}

/// Locate a dependency by slash-separated path across nested manifests.
pub fn resolve_dep(
    _root: &Path,
    root_manifest: &Path,
    quarry_dir: &Path,
    id: &str,
) -> Result<ResolvedDep> {
    validate_dep_id(id)?;
    let segments: Vec<&str> = id.split('/').filter(|s| !s.is_empty()).collect();

    let mut manifest_path = root_manifest.to_path_buf();
    let mut manifest = Manifest::load(&manifest_path)?;
    let mut deps_base = quarry_dir.join("deps");

    for seg in segments.iter().take(segments.len() - 1) {
        manifest.dependencies.get(*seg).with_context(|| {
            format!("dependency {seg} not in {}", manifest_path.display())
        })?;
        let parent_dest = deps_base.join(seg);
        deps_base = parent_dest.join("deps");
        manifest_path = parent_dest.join("Quarry.toml");
        if !manifest_path.is_file() {
            bail!(
                "nested manifest missing at {}; cannot resolve {id}",
                manifest_path.display()
            );
        }
        manifest = Manifest::load(&manifest_path)?;
    }

    let name = segments.last().unwrap();
    let dep = manifest
        .dependencies
        .get(*name)
        .with_context(|| {
            format!("dependency {name} not in {}", manifest_path.display())
        })?
        .clone();
    let dest = deps_base.join(name);

    Ok(ResolvedDep {
        id: segments.join("/"),
        manifest_path,
        dest,
        dep,
    })
}

/// Insert a dependency into the root or a nested manifest.
pub fn insert_dependency(
    root_manifest: &Path,
    quarry_dir: &Path,
    id: &str,
    dep: Dependency,
) -> Result<PathBuf> {
    validate_dep_id(id)?;
    let segments: Vec<&str> = id.split('/').filter(|s| !s.is_empty()).collect();
    if segments.len() == 1 {
        let mut manifest = Manifest::load(root_manifest)?;
        if manifest.dependencies.contains_key(id) {
            bail!("dependency {id} already exists");
        }
        manifest.dependencies.insert(id.to_string(), dep);
        manifest.save(root_manifest)?;
        return Ok(quarry_dir.join("deps").join(id));
    }

    let parent_id = segments[..segments.len() - 1].join("/");
    let leaf = segments.last().unwrap();
    let parent = resolve_dep(
        root_manifest.parent().unwrap_or(root_manifest),
        root_manifest,
        quarry_dir,
        &parent_id,
    )?;
    let mut manifest = Manifest::load(&parent.manifest_path)?;
    if manifest.dependencies.contains_key(*leaf) {
        bail!("dependency {id} already exists");
    }
    manifest.dependencies.insert(leaf.to_string(), dep);
    manifest.save(&parent.manifest_path)?;
    Ok(parent.dest.join("deps").join(leaf))
}

/// Depth-first list of every dependency declared in the root manifest tree.
pub fn walk_deps(root: &Path, quarry_dir: &Path) -> Result<Vec<ResolvedDep>> {
    let root_manifest = root.join("Quarry.toml");
    let root_manifest_data = Manifest::load(&root_manifest)?;
    let mut out = Vec::new();
    walk_manifest(
        &root_manifest,
        &root_manifest,
        &quarry_dir.join("deps"),
        String::new(),
        &root_manifest_data.project,
        &mut out,
    )?;
    Ok(out)
}

fn walk_manifest(
    root_manifest: &Path,
    manifest_path: &Path,
    deps_base: &Path,
    prefix: String,
    root_project: &crate::config::ProjectSection,
    out: &mut Vec<ResolvedDep>,
) -> Result<()> {
    let manifest = Manifest::load(manifest_path)?;
    if manifest_path != root_manifest {
        warn_nested_project_settings(
            manifest_path,
            &manifest.project,
            root_project,
        );
    }
    for (name, dep) in &manifest.dependencies {
        let id = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let dest = deps_base.join(name);
        out.push(ResolvedDep {
            id: id.clone(),
            manifest_path: manifest_path.to_path_buf(),
            dest: dest.clone(),
            dep: dep.clone(),
        });

        let nested = dest.join("Quarry.toml");
        if nested.is_file() {
            walk_manifest(
                root_manifest,
                &nested,
                &dest.join("deps"),
                id,
                root_project,
                out,
            )?;
        }
    }
    Ok(())
}

pub fn warn_nested_project_settings(
    manifest_path: &Path,
    nested: &crate::config::ProjectSection,
    root: &crate::config::ProjectSection,
) {
    if nested.patches_dir != root.patches_dir {
        eprintln!(
            "warning: {} sets patches-dir={:?}; only root patches-dir ({:?}) is used",
            manifest_path.display(),
            nested.patches_dir,
            root.patches_dir
        );
    }
    if nested.quarry_dir != root.quarry_dir {
        eprintln!(
            "warning: {} sets quarry-dir={:?}; only root quarry-dir ({:?}) is used",
            manifest_path.display(),
            nested.quarry_dir,
            root.quarry_dir
        );
    }
}

pub fn update_dep_in_manifest(
    manifest_path: &Path,
    dep_name: &str,
    f: impl FnOnce(&mut Dependency),
) -> Result<()> {
    validate_dep_name(dep_name)?;
    let mut manifest = Manifest::load(manifest_path)?;
    let dep = manifest.dependencies.get_mut(dep_name).with_context(|| {
        format!("dependency {dep_name} in {}", manifest_path.display())
    })?;
    f(dep);
    manifest.save(manifest_path)
}

pub fn remove_dep_from_manifest(
    manifest_path: &Path,
    dep_name: &str,
) -> Result<Dependency> {
    validate_dep_name(dep_name)?;
    let mut manifest = Manifest::load(manifest_path)?;
    let dep = manifest.dependencies.remove(dep_name).with_context(|| {
        format!("dependency {dep_name} not in {}", manifest_path.display())
    })?;
    manifest.save(manifest_path)?;
    Ok(dep)
}

pub fn leaf_name(id: &str) -> &str {
    id.rsplit('/').next().unwrap_or(id)
}
