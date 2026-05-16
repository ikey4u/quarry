use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use git2::{
    build::RepoBuilder, ApplyLocation, Diff, FetchOptions, Oid, Patch,
    Repository,
};
use sha2::{Digest, Sha256};

use crate::config::{is_local_git_path, normalize_git_url};

pub struct GitCheckout {
    pub repo: Repository,
    pub path: PathBuf,
}

pub fn clone_or_fetch(
    url: &str,
    dest: &Path,
    cache: &Path,
    shallow: bool,
) -> Result<GitCheckout> {
    std::fs::create_dir_all(cache).context("create cache dir")?;
    let url = normalize_git_url(url);

    if is_local_git_path(&url) {
        return clone_or_open(&url, dest, shallow);
    }

    let mirror = ensure_mirror(cache, &url, shallow)?;

    if dest.exists() {
        let repo = Repository::open(dest)
            .with_context(|| format!("open {}", dest.display()))?;
        fetch_into(&repo, shallow)?;
        return Ok(GitCheckout {
            repo,
            path: dest.to_path_buf(),
        });
    }

    std::fs::create_dir_all(dest.parent().unwrap_or(dest))
        .context("create deps parent")?;

    let file_url = path_to_file_url(&mirror)?;
    let mut builder = RepoBuilder::new();
    let mut fo = FetchOptions::new();
    if shallow {
        fo.depth(1);
    }
    builder.fetch_options(fo);

    let repo = builder
        .clone(&file_url, dest)
        .or_else(|_| {
            let mut b = RepoBuilder::new();
            if shallow {
                let mut fo = FetchOptions::new();
                fo.depth(1);
                b.fetch_options(fo);
            }
            b.clone(&url, dest)
        })
        .with_context(|| format!("clone {url} into {}", dest.display()))?;

    Ok(GitCheckout {
        repo,
        path: dest.to_path_buf(),
    })
}

fn clone_or_open(url: &str, dest: &Path, shallow: bool) -> Result<GitCheckout> {
    if dest.exists() {
        let repo = Repository::open(dest)
            .with_context(|| format!("open {}", dest.display()))?;
        // Update local path sources on re-sync.
        if repo.find_remote("origin").is_ok() {
            fetch_into(&repo, shallow)?;
        }
        return Ok(GitCheckout {
            repo,
            path: dest.to_path_buf(),
        });
    }
    std::fs::create_dir_all(dest.parent().unwrap_or(dest))
        .context("create parent")?;
    let mut builder = RepoBuilder::new();
    if shallow {
        let mut fo = FetchOptions::new();
        fo.depth(1);
        builder.fetch_options(fo);
    }
    let repo = builder
        .clone(url, dest)
        .with_context(|| format!("clone {url}"))?;
    Ok(GitCheckout {
        repo,
        path: dest.to_path_buf(),
    })
}

fn path_to_file_url(path: &Path) -> Result<String> {
    let abs = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let s = abs.to_string_lossy();
    if cfg!(windows) {
        let stripped = s.replace('\\', "/");
        return Ok(format!("file:///{}", stripped.trim_start_matches('/')));
    }
    Ok(format!("file://{}", s))
}

fn ensure_mirror(cache: &Path, url: &str, shallow: bool) -> Result<PathBuf> {
    let mirrors = cache.join("mirrors");
    std::fs::create_dir_all(&mirrors)?;
    let key = hex::encode(Sha256::digest(url.as_bytes()));
    let bare = mirrors.join(format!("{key}.git"));

    if !bare.is_dir() {
        Repository::init_bare(&bare).context("init bare mirror")?;
        let repo = Repository::open(&bare)?;
        repo.remote("origin", url).context("add origin")?;
    }

    let repo = Repository::open(&bare).context("open mirror")?;
    fetch_into(&repo, shallow)?;
    Ok(bare)
}

fn fetch_into(repo: &Repository, shallow: bool) -> Result<()> {
    let mut remote = repo
        .find_remote("origin")
        .or_else(|_| repo.find_remote("upstream"))
        .context("find remote origin")?;
    let mut fo = FetchOptions::new();
    if shallow {
        fo.depth(1);
    }
    remote
        .fetch(&[] as &[&str], Some(&mut fo), None)
        .context("fetch")?;
    Ok(())
}

const SHALLOW_HINT: &str =
    ". If shallow=true, set shallow=false or ensure the commit is reachable (try full fetch)";

pub fn resolve_rev(repo: &Repository, rev: &str, shallow: bool) -> Result<Oid> {
    let hint = if shallow { SHALLOW_HINT } else { "" };
    repo.revparse_single(rev)
        .with_context(|| format!("resolve rev {rev}{hint}"))
        .and_then(|obj| {
            obj.peel_to_commit()
                .context("peel to commit")
                .map(|c| c.id())
        })
}

pub fn checkout_rev(
    repo: &Repository,
    rev: &str,
    shallow: bool,
) -> Result<Oid> {
    let hint = if shallow { SHALLOW_HINT } else { "" };
    let oid = resolve_rev(repo, rev, shallow)?;
    let commit = repo.find_commit(oid).context("find commit")?;
    let tree = commit.tree().context("commit tree")?;
    repo.checkout_tree(tree.as_object(), None)
        .with_context(|| format!("checkout tree at {rev}{hint}"))?;
    repo.set_head_detached(oid).context("detach HEAD")?;
    Ok(oid)
}

pub fn head_oid(repo: &Repository) -> Result<Oid> {
    let head = repo.head().context("HEAD")?;
    Ok(head.peel_to_commit().context("peel HEAD")?.id())
}

pub fn diff_tree_to_workdir(repo: &Repository, commit: Oid) -> Result<String> {
    let patches = diff_commit_to_patch_blobs(repo, commit)?;
    Ok(patches.join("\n"))
}

pub fn diff_commit_to_patch_blobs(
    repo: &Repository,
    commit: Oid,
) -> Result<Vec<String>> {
    let commit = repo.find_commit(commit).context("find commit")?;
    let tree = commit.tree().context("commit tree")?;
    let diff = repo
        .diff_tree_to_workdir(Some(&tree), None)
        .context("diff tree to workdir")?;

    let mut out = Vec::new();
    for i in 0..diff.deltas().len() {
        let Some(mut patch) =
            Patch::from_diff(&diff, i).context("patch from diff")?
        else {
            continue;
        };
        let buf = patch.to_buf().context("patch to buf")?;
        let text = String::from_utf8_lossy(&buf).into_owned();
        if !text.trim().is_empty() {
            out.push(text);
        }
    }
    Ok(out)
}

pub fn apply_patch(repo: &Repository, patch_text: &str) -> Result<()> {
    apply_patch_with_check(repo, patch_text, false)
}

pub fn check_patch(repo: &Repository, patch_text: &str) -> Result<()> {
    apply_patch_with_check(repo, patch_text, true)
}

fn apply_patch_with_check(
    repo: &Repository,
    patch_text: &str,
    check_only: bool,
) -> Result<()> {
    for section in split_patch_sections(patch_text) {
        if section.trim().is_empty() {
            continue;
        }
        let diff = Diff::from_buffer(section.as_bytes())
            .context("parse patch diff")?;
        let mut opts = git2::ApplyOptions::new();
        opts.check(check_only);
        repo.apply(&diff, ApplyLocation::WorkDir, Some(&mut opts))
            .with_context(|| {
                if check_only {
                    "check patch"
                } else {
                    "apply patch section"
                }
            })?;
    }
    Ok(())
}

/// Split concatenated git patches on `diff --git` boundaries (byte-safe).
pub fn split_patch_sections(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let marker = b"\ndiff --git ";
    let mut starts = vec![0usize];
    let mut pos = 0usize;
    while pos < bytes.len() {
        if let Some(rel) =
            bytes[pos..].windows(marker.len()).position(|w| w == marker)
        {
            let next = pos + rel + 1; // skip leading newline
            if next > starts.last().copied().unwrap_or(0) {
                starts.push(next);
            }
            pos = next + marker.len();
        } else {
            break;
        }
    }
    let mut sections = Vec::new();
    for (i, &start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(bytes.len());
        if start < end {
            let slice = &text[start..end];
            if slice.trim().is_empty() {
                continue;
            }
            sections.push(slice);
        }
    }
    if sections.is_empty() && !text.trim().is_empty() {
        sections.push(text);
    }
    sections
}

pub fn reset_hard(repo: &Repository, oid: Oid) -> Result<()> {
    let obj = repo.find_object(oid, None).context("find object")?;
    repo.reset(&obj, git2::ResetType::Hard, None)
        .context("reset hard")?;
    Ok(())
}

pub fn resolve_remote_rev(
    url: &str,
    rev: &str,
    cache: &Path,
    shallow: bool,
) -> Result<String> {
    let tmp = tempfile::tempdir().context("temp dir")?;
    let checkout = clone_or_fetch(url, tmp.path(), cache, shallow)?;
    let oid = checkout_rev(&checkout.repo, rev, shallow)?;
    Ok(oid.to_string())
}

#[cfg(test)]
mod tests {
    use super::split_patch_sections;

    #[test]
    fn split_multiple_patches() {
        let text = "diff --git a/foo b/foo\n--- a/foo\n+++ b/foo\n+1\n\ndiff --git a/bar b/bar\n--- a/bar\n+++ b/bar\n+2\n";
        let parts = split_patch_sections(text);
        assert_eq!(parts.len(), 2);
    }
}
