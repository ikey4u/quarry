use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::{config::Manifest, deps};

pub struct Project {
    pub root: PathBuf,
    pub manifest_path: PathBuf,
    pub manifest: Manifest,
}

/// Paths resolved from the root manifest (shared across nested deps).
#[derive(Debug, Clone)]
pub struct SyncContext {
    pub root: PathBuf,
    pub quarry_dir: PathBuf,
    pub patches_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub deps_dir: PathBuf,
}

impl Project {
    pub fn discover(start: &Path) -> Result<Self> {
        let root = find_root(start).context(
            "no Quarry.toml found; run from a project root or use -C",
        )?;
        let manifest_path = root.join("Quarry.toml");
        let manifest = Manifest::load(&manifest_path)?;
        Ok(Self {
            root,
            manifest_path,
            manifest,
        })
    }

    pub fn sync_context(&self) -> SyncContext {
        SyncContext::from_project(self)
    }

    pub fn quarry_dir(&self) -> PathBuf {
        self.root.join(&self.manifest.project.quarry_dir)
    }

    pub fn patches_dir(&self) -> PathBuf {
        self.root.join(&self.manifest.project.patches_dir)
    }

    pub fn deps_dir(&self) -> PathBuf {
        self.quarry_dir().join("deps")
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.quarry_dir().join("cache")
    }

    pub fn dep_path(&self, id: &str) -> Result<PathBuf> {
        Ok(self.resolve(id)?.dest)
    }

    pub fn resolve(&self, id: &str) -> Result<deps::ResolvedDep> {
        deps::resolve_dep(
            &self.root,
            &self.manifest_path,
            &self.quarry_dir(),
            id,
        )
    }

    pub fn all_deps(&self) -> Result<Vec<deps::ResolvedDep>> {
        deps::walk_deps(&self.root, &self.quarry_dir())
    }
}

impl SyncContext {
    pub fn from_project(project: &Project) -> Self {
        let quarry_dir = project.quarry_dir();
        Self {
            root: project.root.clone(),
            quarry_dir: quarry_dir.clone(),
            patches_dir: project.patches_dir(),
            cache_dir: quarry_dir.join("cache"),
            deps_dir: quarry_dir.join("deps"),
        }
    }
}

fn find_root(start: &Path) -> Option<PathBuf> {
    let mut dir = if start.is_dir() {
        start.to_path_buf()
    } else {
        start.parent()?.to_path_buf()
    };
    loop {
        if dir.join("Quarry.toml").is_file() {
            return Some(dir);
        }
        if !dir.pop() {
            return None;
        }
    }
}

pub fn meta_path(quarry_dir: &Path, dep_id: &str) -> PathBuf {
    let key = dep_id.replace('/', "__");
    quarry_dir.join("meta").join(format!("{key}.oid"))
}

pub fn edit_marker_path(quarry_dir: &Path, dep_id: &str) -> PathBuf {
    let key = dep_id.replace('/', "__");
    quarry_dir.join("edit").join(format!("{key}.oid"))
}
