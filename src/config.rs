use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Manifest {
    pub project: ProjectSection,
    #[serde(default)]
    pub dependencies: BTreeMap<String, Dependency>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ProjectSection {
    pub name: Option<String>,
    #[serde(default = "default_quarry_dir")]
    pub quarry_dir: String,
    #[serde(default = "default_patches_dir")]
    pub patches_dir: String,
}

fn default_quarry_dir() -> String {
    ".quarry".into()
}

fn default_patches_dir() -> String {
    "patches".into()
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Dependency {
    pub source: String,
    pub rev: String,
    #[serde(default)]
    pub shallow: bool,
    pub hash: Option<String>,
    #[serde(default)]
    pub patches: Vec<PatchRef>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct PatchRef {
    pub path: String,
}

impl Manifest {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("read manifest {}", path.display()))?;
        let manifest: Manifest = toml::from_str(&text)
            .with_context(|| format!("parse manifest {}", path.display()))?;
        for name in manifest.dependencies.keys() {
            validate_dep_name(name)
                .with_context(|| format!("invalid dependency name {name:?}"))?;
        }
        Ok(manifest)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        for name in self.dependencies.keys() {
            validate_dep_name(name)
                .with_context(|| format!("invalid dependency name {name:?}"))?;
        }
        let text =
            toml::to_string_pretty(self).context("serialize manifest")?;
        std::fs::write(path, text)
            .with_context(|| format!("write manifest {}", path.display()))?;
        Ok(())
    }

    pub fn new_project(name: &str) -> Self {
        Self {
            project: ProjectSection {
                name: Some(name.to_string()),
                quarry_dir: default_quarry_dir(),
                patches_dir: default_patches_dir(),
            },
            dependencies: BTreeMap::new(),
        }
    }
}

impl Dependency {
    pub fn parse_source(&self) -> Result<SourceKind> {
        if let Some(rest) = self.source.strip_prefix("git+") {
            return Ok(SourceKind::Git(normalize_git_url(rest)));
        }
        if self.source.starts_with("http://")
            || self.source.starts_with("https://")
            || self.source.starts_with("file://")
            || Path::new(&self.source).is_file()
        {
            return Ok(SourceKind::Archive(self.source.clone()));
        }
        bail!(
            "unsupported source {:?}; use git+<url> or https://... archive URL",
            self.source
        );
    }

    pub fn is_git(&self) -> bool {
        matches!(self.parse_source(), Ok(SourceKind::Git(_)))
    }
}

#[derive(Debug, Clone)]
pub enum SourceKind {
    Git(String),
    Archive(String),
}

/// Normalize git+ URL to something libgit2 accepts.
pub fn normalize_git_url(url: &str) -> String {
    if let Some(rest) = url.strip_prefix("file://") {
        return Path::new(rest).to_string_lossy().into_owned();
    }
    url.to_string()
}

pub fn is_local_git_path(url: &str) -> bool {
    Path::new(url).exists()
}

pub fn is_full_git_sha(rev: &str) -> bool {
    rev.len() == 40 && rev.chars().all(|c| c.is_ascii_hexdigit())
}

pub fn validate_dep_name(name: &str) -> Result<()> {
    if name.is_empty() {
        bail!("dependency name cannot be empty");
    }
    if name.contains('/') || name.contains('\\') {
        bail!("dependency name cannot contain path separators: {name}");
    }
    if name.contains("..") {
        bail!("dependency name cannot contain '..': {name}");
    }
    if name == "." || name == ".." {
        bail!("invalid dependency name: {name}");
    }
    Ok(())
}

pub fn validate_dep_id(id: &str) -> Result<()> {
    let segments: Vec<&str> = id.split('/').filter(|s| !s.is_empty()).collect();
    if segments.is_empty() {
        bail!("dependency id cannot be empty");
    }
    for seg in segments {
        validate_dep_name(seg)?;
    }
    Ok(())
}

pub fn patch_file_path(patches_dir: &Path, patch: &PatchRef) -> PathBuf {
    patches_dir.join(&patch.path)
}
