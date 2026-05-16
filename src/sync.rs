use std::{fs, path::Path};

use anyhow::{bail, Context, Result};

use crate::{
    archive,
    config::{Manifest, ProjectSection, SourceKind},
    deps::{self, ResolvedDep},
    git, patches,
    project::{meta_path, Project, SyncContext},
};

struct SyncLock {
    path: std::path::PathBuf,
}

impl SyncLock {
    fn acquire(quarry_dir: &Path) -> Result<Self> {
        fs::create_dir_all(quarry_dir)?;
        let path = quarry_dir.join("sync.lock");
        let path_display = path.display().to_string();
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(_) => Ok(Self { path }),
            Err(e) => Err(anyhow::Error::from(e).context(format!(
                "could not acquire {path_display}; another quarry sync may be running"
            ))),
        }
    }
}

impl Drop for SyncLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub fn sync_all(
    project: &Project,
    only: Option<&str>,
    continue_on_error: bool,
) -> Result<()> {
    let ctx = project.sync_context();
    let _lock = SyncLock::acquire(&ctx.quarry_dir)?;
    prepare_quarry(&ctx)?;

    let mut errors: Vec<(String, anyhow::Error)> = Vec::new();

    if let Some(id) = only {
        if let Err(e) = sync_subtree(&ctx, project, id) {
            if continue_on_error {
                errors.push((id.to_string(), e));
            } else {
                return Err(e);
            }
        }
    } else if let Err(e) = sync_manifest_tree(
        &ctx,
        &project.manifest_path,
        &ctx.deps_dir,
        "",
        &mut errors,
        continue_on_error,
    ) {
        if !continue_on_error {
            return Err(e);
        }
    }

    report_sync_errors(&errors)?;
    Ok(())
}

fn sync_subtree(ctx: &SyncContext, project: &Project, id: &str) -> Result<()> {
    let resolved = project.resolve(id)?;
    sync_one(ctx, &resolved)?;
    let nested = resolved.dest.join("Quarry.toml");
    if nested.is_file() {
        let mut errors = Vec::new();
        sync_manifest_tree(
            ctx,
            &nested,
            &resolved.dest.join("deps"),
            &resolved.id,
            &mut errors,
            false,
        )?;
        report_sync_errors(&errors)?;
    }
    Ok(())
}

fn sync_manifest_tree(
    ctx: &SyncContext,
    manifest_path: &Path,
    deps_base: &Path,
    prefix: &str,
    errors: &mut Vec<(String, anyhow::Error)>,
    continue_on_error: bool,
) -> Result<()> {
    let manifest = Manifest::load(manifest_path)?;
    let root_project = root_project_section(ctx);

    if manifest_path != ctx.root.join("Quarry.toml") {
        deps::warn_nested_project_settings(
            manifest_path,
            &manifest.project,
            &root_project,
        );
    }

    for (name, dep) in &manifest.dependencies {
        let id = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let dest = deps_base.join(name);
        let resolved = ResolvedDep {
            id: id.clone(),
            manifest_path: manifest_path.to_path_buf(),
            dest,
            dep: dep.clone(),
        };

        match sync_one(ctx, &resolved) {
            Ok(()) => {}
            Err(e) => {
                if continue_on_error {
                    errors.push((id.clone(), e));
                    continue;
                } else {
                    return Err(e);
                }
            }
        }

        let nested = resolved.dest.join("Quarry.toml");
        if nested.is_file() {
            if let Err(e) = sync_manifest_tree(
                ctx,
                &nested,
                &resolved.dest.join("deps"),
                &resolved.id,
                errors,
                continue_on_error,
            ) {
                if continue_on_error {
                    errors.push((format!("{id}/…"), e));
                } else {
                    return Err(e);
                }
            }
        }
    }
    Ok(())
}

fn root_project_section(ctx: &SyncContext) -> ProjectSection {
    Manifest::load(&ctx.root.join("Quarry.toml"))
        .map(|m| m.project)
        .unwrap_or(ProjectSection {
            name: None,
            quarry_dir: ".quarry".into(),
            patches_dir: "patches".into(),
        })
}

fn report_sync_errors(errors: &[(String, anyhow::Error)]) -> Result<()> {
    if errors.is_empty() {
        return Ok(());
    }
    eprintln!("\nquarry sync completed with {} error(s):", errors.len());
    for (id, err) in errors {
        eprintln!("  {id}: {err:#}");
    }
    bail!("sync failed for {} dependencies", errors.len());
}

fn prepare_quarry(ctx: &SyncContext) -> Result<()> {
    fs::create_dir_all(&ctx.quarry_dir).context("create .quarry")?;
    fs::create_dir_all(&ctx.cache_dir).context("create cache")?;
    fs::create_dir_all(&ctx.deps_dir).context("create deps")?;
    fs::create_dir_all(ctx.quarry_dir.join("meta")).context("create meta")?;
    Ok(())
}

pub fn sync_one(ctx: &SyncContext, resolved: &ResolvedDep) -> Result<()> {
    eprintln!("sync {} -> {}", resolved.id, resolved.dest.display());
    fs::create_dir_all(resolved.dest.parent().unwrap_or(&resolved.dest)).ok();

    match resolved.dep.parse_source()? {
        SourceKind::Git(url) => {
            let checkout = git::clone_or_fetch(
                &url,
                &resolved.dest,
                &ctx.cache_dir,
                resolved.dep.shallow,
            )?;
            let oid = git::checkout_rev(
                &checkout.repo,
                &resolved.dep.rev,
                resolved.dep.shallow,
            )?;
            save_meta(ctx, &resolved.id, &oid.to_string())?;
            patches::apply_dep_patches(
                ctx,
                &resolved.id,
                &resolved.dep,
                &checkout.repo,
            )?;
        }
        SourceKind::Archive(url) => {
            let fingerprint = archive::sync_archive(
                &resolved.dep,
                &url,
                &resolved.dest,
                &ctx.cache_dir,
            )?;
            save_meta(ctx, &resolved.id, &fingerprint)?;
        }
    }

    Ok(())
}

fn save_meta(ctx: &SyncContext, dep_id: &str, value: &str) -> Result<()> {
    let path = meta_path(&ctx.quarry_dir, dep_id);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, value).context("write meta")?;
    Ok(())
}

pub fn read_meta(quarry_dir: &Path, dep_id: &str) -> Result<Option<String>> {
    let path = meta_path(quarry_dir, dep_id);
    if !path.is_file() {
        return Ok(None);
    }
    Ok(Some(fs::read_to_string(&path)?.trim().to_string()))
}

pub fn verify_project(project: &Project) -> Result<()> {
    let ctx = project.sync_context();
    let mut ok = true;
    let mut checked = false;

    for resolved in project.all_deps()? {
        checked = true;
        if !resolved.dest.is_dir() {
            eprintln!("MISSING: {}", resolved.id);
            ok = false;
            continue;
        }
        if let Err(e) = verify_one(&ctx, &resolved) {
            eprintln!("FAIL: {}: {e:#}", resolved.id);
            ok = false;
        } else {
            eprintln!("OK: {}", resolved.id);
        }
    }

    if !checked {
        for (name, dep) in &project.manifest.dependencies {
            let dest = ctx.deps_dir.join(name);
            if !dest.is_dir() {
                eprintln!("MISSING: {name}");
                ok = false;
                continue;
            }
            let resolved = ResolvedDep {
                id: name.clone(),
                manifest_path: project.manifest_path.clone(),
                dest,
                dep: dep.clone(),
            };
            if let Err(e) = verify_one(&ctx, &resolved) {
                eprintln!("FAIL: {name}: {e:#}");
                ok = false;
            } else {
                eprintln!("OK: {name}");
            }
        }
    }

    if !ok {
        bail!("verify failed");
    }
    Ok(())
}

fn verify_one(ctx: &SyncContext, resolved: &ResolvedDep) -> Result<()> {
    if !resolved.dest.is_dir() {
        bail!("not synced: {}", resolved.dest.display());
    }

    match resolved.dep.parse_source()? {
        SourceKind::Git(_) => {
            let repo =
                git2::Repository::open(&resolved.dest).context("open repo")?;
            let expected = git::resolve_rev(
                &repo,
                &resolved.dep.rev,
                resolved.dep.shallow,
            )?;
            if let Some(stored) = read_meta(&ctx.quarry_dir, &resolved.id)? {
                if stored != expected.to_string() {
                    bail!("meta oid {stored} != manifest rev {expected}");
                }
            }
            let probe = git2::Repository::open(&resolved.dest)?;
            git::reset_hard(&probe, expected)?;
            patches::check_dep_patches(
                ctx,
                &resolved.id,
                &resolved.dep,
                &probe,
            )?;
        }
        SourceKind::Archive(_) => {
            let fingerprint = archive::directory_fingerprint(&resolved.dest)?;
            if let Some(stored) = read_meta(&ctx.quarry_dir, &resolved.id)? {
                if stored != fingerprint {
                    bail!(
                        "extracted tree fingerprint mismatch (run `quarry sync {}`)",
                        resolved.id
                    );
                }
            } else {
                bail!(
                    "no sync metadata for archive {}; run `quarry sync`",
                    resolved.id
                );
            }
        }
    }
    Ok(())
}

pub mod status {
    use super::*;
    use crate::project::edit_marker_path;

    pub fn print(project: &Project) -> Result<()> {
        let ctx = project.sync_context();
        println!("project: {}", project.root.display());
        println!("quarry:  {}", ctx.quarry_dir.display());
        println!("patches: {}", ctx.patches_dir.display());
        println!();

        let deps = project.all_deps()?;
        if deps.is_empty() && !project.manifest.dependencies.is_empty() {
            for (name, dep) in &project.manifest.dependencies {
                print_dep(&ctx, name, dep, &ctx.deps_dir.join(name))?;
            }
            return Ok(());
        }

        for resolved in &deps {
            print_dep(&ctx, &resolved.id, &resolved.dep, &resolved.dest)?;
        }
        Ok(())
    }

    fn print_dep(
        ctx: &SyncContext,
        id: &str,
        dep: &crate::config::Dependency,
        dest: &Path,
    ) -> Result<()> {
        if !dest.exists() {
            println!("{id}: not synced");
            return Ok(());
        }

        let mut flags = Vec::new();

        if dep.is_git() {
            if let Ok(repo) = git2::Repository::open(dest) {
                if let Ok(manifest_oid) =
                    git::resolve_rev(&repo, &dep.rev, dep.shallow)
                {
                    if let Ok(Some(meta)) = read_meta(&ctx.quarry_dir, id) {
                        if meta != manifest_oid.to_string() {
                            flags.push("meta-drift");
                        }
                    }
                }
                if let Ok(oid) = git::resolve_rev(&repo, &dep.rev, dep.shallow)
                {
                    let diff = git::diff_tree_to_workdir(&repo, oid)
                        .unwrap_or_default();
                    if !diff.trim().is_empty() {
                        flags.push("dirty");
                    }
                }
            }
        } else if let Ok(fp) = archive::directory_fingerprint(dest) {
            if let Ok(Some(meta)) = read_meta(&ctx.quarry_dir, id) {
                if meta != fp {
                    flags.push("meta-drift");
                }
            }
        }

        if edit_marker_path(&ctx.quarry_dir, id).is_file() {
            flags.push("editing");
        }

        let patch_paths =
            patches::collect_patch_paths(&ctx.patches_dir, id, dep)?;
        let flag_str = if flags.is_empty() {
            "ok".to_string()
        } else {
            flags.join(",")
        };

        println!(
            "{id}: rev={} patches={} status={flag_str}",
            dep.rev,
            patch_paths.len()
        );
        Ok(())
    }
}

pub mod update {
    use super::*;
    use crate::deps;

    pub fn update_dep(
        project: &Project,
        id: &str,
        new_rev: Option<&str>,
    ) -> Result<()> {
        if let Some(rev) = new_rev {
            let resolved = project.resolve(id)?;
            deps::update_dep_in_manifest(
                &resolved.manifest_path,
                deps::leaf_name(id),
                |d| {
                    d.rev = rev.to_string();
                },
            )?;
        }

        let project = Project::discover(&project.root)?;
        let resolved = project.resolve(id)?;
        let ctx = project.sync_context();
        let _lock = SyncLock::acquire(&ctx.quarry_dir)?;
        prepare_quarry(&ctx)?;

        if !resolved.dep.is_git() {
            sync_one(&ctx, &resolved)?;
            return Ok(());
        }

        let url = match resolved.dep.parse_source()? {
            SourceKind::Git(u) => u,
            _ => unreachable!(),
        };

        let checkout = git::clone_or_fetch(
            &url,
            &resolved.dest,
            &ctx.cache_dir,
            resolved.dep.shallow,
        )?;
        let oid = git::checkout_rev(
            &checkout.repo,
            &resolved.dep.rev,
            resolved.dep.shallow,
        )?;
        save_meta(&ctx, &resolved.id, &oid.to_string())?;

        let mut conflicts = Vec::new();
        for path in patches::collect_patch_paths(
            &ctx.patches_dir,
            &resolved.id,
            &resolved.dep,
        )? {
            let text = patches::read_patch_file(&path)?;
            if text.trim().is_empty() {
                continue;
            }
            if let Err(e) = git::apply_patch(&checkout.repo, &text) {
                conflicts.push((path.display().to_string(), e));
            }
        }

        if !conflicts.is_empty() {
            for (p, e) in &conflicts {
                eprintln!("CONFLICT applying {p}: {e:#}");
            }
            bail!(
                "{} patch(es) failed on {}; resolve conflicts and run `quarry patch {id}`",
                conflicts.len(),
                resolved.dest.display()
            );
        }

        let nested = resolved.dest.join("Quarry.toml");
        if nested.is_file() {
            let mut errors = Vec::new();
            sync_manifest_tree(
                &ctx,
                &nested,
                &resolved.dest.join("deps"),
                &resolved.id,
                &mut errors,
                false,
            )?;
            report_sync_errors(&errors)?;
        }

        eprintln!("updated {}", resolved.id);
        Ok(())
    }
}

pub fn bump_dep(project: &Project, id: &str, rev: &str) -> Result<()> {
    update::update_dep(project, id, Some(rev))
}
