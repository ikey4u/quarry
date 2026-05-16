use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use walkdir::WalkDir;

use crate::{
    config::{patch_file_path, Dependency, PatchRef},
    git,
    project::SyncContext,
};

/// Patches from manifest entries plus auto-discovered `patches/<id>/*.patch`.
pub fn collect_patch_paths(
    patches_dir: &Path,
    dep_id: &str,
    dep: &Dependency,
) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    let mut seen = HashSet::new();

    let mut add = |p: PathBuf| {
        let key = p
            .canonicalize()
            .unwrap_or(p.clone())
            .to_string_lossy()
            .into_owned();
        if seen.insert(key) {
            paths.push(p);
        }
    };

    for p in &dep.patches {
        add(patch_file_path(patches_dir, p));
    }

    let auto_dir =
        patches_dir.join(dep_id.replace('/', std::path::MAIN_SEPARATOR_STR));
    if auto_dir.is_dir() {
        let mut discovered: Vec<PathBuf> = WalkDir::new(&auto_dir)
            .min_depth(1)
            .max_depth(1)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_type().is_file()
                    && e.path().extension().is_some_and(|x| x == "patch")
            })
            .map(|e| e.path().to_path_buf())
            .collect();
        discovered.sort();
        for p in discovered {
            add(p);
        }
    }

    Ok(paths)
}

pub fn read_patch_file(path: &Path) -> Result<String> {
    fs::read_to_string(path)
        .with_context(|| format!("read patch {}", path.display()))
}

pub fn apply_dep_patches(
    ctx: &SyncContext,
    dep_id: &str,
    dep: &Dependency,
    repo: &git2::Repository,
) -> Result<()> {
    for path in collect_patch_paths(&ctx.patches_dir, dep_id, dep)? {
        let text = read_patch_file(&path)?;
        if text.trim().is_empty() {
            continue;
        }
        git::apply_patch(repo, &text)
            .with_context(|| format!("apply patch {}", path.display()))?;
    }
    Ok(())
}

pub fn check_dep_patches(
    ctx: &SyncContext,
    dep_id: &str,
    dep: &Dependency,
    repo: &git2::Repository,
) -> Result<()> {
    for path in collect_patch_paths(&ctx.patches_dir, dep_id, dep)? {
        let text = read_patch_file(&path)?;
        if text.trim().is_empty() {
            continue;
        }
        git::check_patch(repo, &text)
            .with_context(|| format!("check patch {}", path.display()))?;
    }
    Ok(())
}

pub fn register_patch_in_manifest(
    manifest_path: &Path,
    dep_leaf: &str,
    patch_rel: &str,
) -> Result<()> {
    let mut manifest = crate::config::Manifest::load(manifest_path)?;
    let dep = manifest
        .dependencies
        .get_mut(dep_leaf)
        .with_context(|| format!("dependency {dep_leaf}"))?;
    dep.patches.retain(|p| p.path != patch_rel);
    dep.patches.push(PatchRef {
        path: patch_rel.to_string(),
    });
    manifest.save(manifest_path)
}

/// Remove other auto-discovered patch files when refreshing `changes.patch`.
pub fn prune_other_patches(
    patches_dir: &Path,
    dep_id: &str,
    keep: &Path,
) -> Result<()> {
    let auto_dir =
        patches_dir.join(dep_id.replace('/', std::path::MAIN_SEPARATOR_STR));
    if !auto_dir.is_dir() {
        return Ok(());
    }
    let keep = keep.canonicalize().unwrap_or_else(|_| keep.to_path_buf());
    for entry in fs::read_dir(&auto_dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "patch") {
            let canon = path.canonicalize().unwrap_or(path.clone());
            if canon != keep
                && path.file_name().is_some_and(|n| n != "changes.patch")
            {
                fs::remove_file(&path)?;
            }
        }
    }
    Ok(())
}

pub fn clear_manifest_patches(
    manifest_path: &Path,
    dep_leaf: &str,
) -> Result<()> {
    let mut manifest = crate::config::Manifest::load(manifest_path)?;
    if let Some(dep) = manifest.dependencies.get_mut(dep_leaf) {
        dep.patches.clear();
        manifest.save(manifest_path)?;
    }
    Ok(())
}
