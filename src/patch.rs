use std::fs;

use anyhow::{bail, Context, Result};
use git2::Oid;

use crate::{
    config::{patch_file_path, PatchRef, SourceKind},
    deps::{self, leaf_name},
    git, patches as patch_files,
    project::{edit_marker_path, Project},
};

fn baseline_oid(
    project: &Project,
    resolved: &deps::ResolvedDep,
) -> Result<Oid> {
    let repo = git2::Repository::open(&resolved.dest)
        .context("open dependency repo")?;
    let marker = edit_marker_path(&project.quarry_dir(), &resolved.id);
    if marker.is_file() {
        let s = fs::read_to_string(&marker)?.trim().to_string();
        return s.parse::<Oid>().context("parse edit baseline oid");
    }
    git::resolve_rev(&repo, &resolved.dep.rev, resolved.dep.shallow)
}

pub fn generate_patch(project: &Project, id: &str) -> Result<()> {
    let resolved = project.resolve(id)?;
    if !resolved.dep.is_git() {
        bail!("patch only supported for git dependencies");
    }
    if !resolved.dest.is_dir() {
        bail!("{id} not synced; run `quarry sync` first");
    }

    let repo = git2::Repository::open(&resolved.dest)
        .context("open dependency repo")?;
    let oid = baseline_oid(project, &resolved)?;
    let sections = git::diff_commit_to_patch_blobs(&repo, oid)?;
    if sections.is_empty() {
        println!("no changes for {id}");
        return Ok(());
    }
    let diff = sections.join("\n");

    let patch_rel = format!("{id}/changes.patch");
    let patch_abs = patch_file_path(
        &project.patches_dir(),
        &PatchRef {
            path: patch_rel.clone(),
        },
    );
    if let Some(parent) = patch_abs.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&patch_abs, &diff).context("write patch file")?;

    patch_files::prune_other_patches(&project.patches_dir(), id, &patch_abs)?;
    patch_files::register_patch_in_manifest(
        &resolved.manifest_path,
        leaf_name(id),
        &patch_rel,
    )?;

    println!("wrote patch {}", patch_abs.display());
    Ok(())
}

pub fn show_diff(project: &Project, id: &str) -> Result<()> {
    let resolved = project.resolve(id)?;
    if !resolved.dep.is_git() {
        bail!("diff only supported for git dependencies");
    }
    let repo = git2::Repository::open(&resolved.dest).context("open repo")?;
    let oid = baseline_oid(project, &resolved)?;
    let diff = git::diff_tree_to_workdir(&repo, oid)?;
    if diff.trim().is_empty() {
        println!("(no changes)");
    } else {
        print!("{diff}");
    }
    Ok(())
}

/// Pin dependency: default = current HEAD; `--manifest-rev` = resolve `rev` field in toml.
pub fn pin_dependency(
    project: &Project,
    id: &str,
    use_manifest_rev: bool,
) -> Result<()> {
    let resolved = project.resolve(id)?;
    let sha = match resolved.dep.parse_source()? {
        SourceKind::Git(url) => {
            if use_manifest_rev {
                if resolved.dest.is_dir() {
                    if let Ok(repo) = git2::Repository::open(&resolved.dest) {
                        git::resolve_rev(
                            &repo,
                            &resolved.dep.rev,
                            resolved.dep.shallow,
                        )?
                        .to_string()
                    } else {
                        git::resolve_remote_rev(
                            &url,
                            &resolved.dep.rev,
                            &project.cache_dir(),
                            resolved.dep.shallow,
                        )?
                    }
                } else {
                    git::resolve_remote_rev(
                        &url,
                        &resolved.dep.rev,
                        &project.cache_dir(),
                        resolved.dep.shallow,
                    )?
                }
            } else if resolved.dest.is_dir() {
                let repo = git2::Repository::open(&resolved.dest)
                    .context("open repo")?;
                git::head_oid(&repo)?.to_string()
            } else {
                bail!("{id} not synced; run `quarry sync` before pinning HEAD");
            }
        }
        SourceKind::Archive(_) => resolved.dep.rev.clone(),
    };

    deps::update_dep_in_manifest(
        &resolved.manifest_path,
        leaf_name(id),
        |d| {
            d.rev = sha.clone();
        },
    )?;
    println!("pinned {id} -> {sha}");
    Ok(())
}

pub fn prepare_edit(project: &Project, id: &str) -> Result<()> {
    let resolved = project.resolve(id)?;
    if !resolved.dep.is_git() {
        bail!("edit only supported for git dependencies");
    }
    if !resolved.dest.is_dir() {
        bail!("{id} not synced; run `quarry sync` first");
    }

    let repo = git2::Repository::open(&resolved.dest).context("open repo")?;
    let oid = git::resolve_rev(&repo, &resolved.dep.rev, resolved.dep.shallow)?;
    let marker = edit_marker_path(&project.quarry_dir(), id);
    if let Some(parent) = marker.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&marker, oid.to_string()).context("write edit marker")?;
    println!(
        "ready to edit {} (baseline {})",
        resolved.dest.display(),
        oid
    );
    Ok(())
}
