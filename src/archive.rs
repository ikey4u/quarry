use std::{
    fs::File,
    io::{copy, Read},
    path::{Component, Path, PathBuf},
};

use anyhow::{bail, Context, Result};
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use tar::Archive;
use walkdir::WalkDir;
use zip::ZipArchive;

use crate::config::Dependency;

pub fn sync_archive(
    dep: &Dependency,
    url: &str,
    dest: &Path,
    cache_dir: &Path,
) -> Result<String> {
    let archive_path =
        download_cached(url, cache_dir, &dep.rev, dep.hash.as_deref())?;
    if dest.exists() {
        std::fs::remove_dir_all(dest).ok();
    }
    std::fs::create_dir_all(dest.parent().unwrap_or(dest))
        .context("create parent")?;
    extract_archive(&archive_path, dest)?;
    let fingerprint = directory_fingerprint(dest)?;
    if let Some(expected) = dep.hash.as_deref() {
        // hash on manifest applies to downloaded archive bytes (checked in download_cached)
        let _ = expected;
    }
    Ok(fingerprint)
}

fn download_cached(
    url: &str,
    cache_dir: &Path,
    rev: &str,
    expected_hash: Option<&str>,
) -> Result<PathBuf> {
    std::fs::create_dir_all(cache_dir).context("create cache")?;

    if let Some(local) = local_archive_path(url) {
        if let Some(expected) = expected_hash {
            let body = std::fs::read(&local).context("read local archive")?;
            check_digest(&body, expected)?;
        }
        return Ok(local);
    }

    let key = cache_key(url, rev, expected_hash);
    let path = cache_dir.join("archives").join(&key);

    if !path.is_file() {
        eprintln!("download {url}");
        let response = ureq::get(url)
            .call()
            .with_context(|| format!("GET {url}"))?;
        if !(200..300).contains(&response.status()) {
            bail!("HTTP {} for {url}", response.status());
        }
        let mut body = Vec::new();
        response
            .into_reader()
            .read_to_end(&mut body)
            .context("read body")?;
        if let Some(expected) = expected_hash {
            check_digest(&body, expected)?;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, &body).context("write cache")?;
    } else if let Some(expected) = expected_hash {
        let body = std::fs::read(&path).context("read cached archive")?;
        check_digest(&body, expected)?;
    }

    Ok(path)
}

fn local_archive_path(url: &str) -> Option<PathBuf> {
    if let Some(rest) = url.strip_prefix("file://") {
        let p = PathBuf::from(rest);
        if p.is_file() {
            return Some(p);
        }
    }
    let p = PathBuf::from(url);
    if p.is_file() {
        return Some(p);
    }
    None
}

fn cache_key(url: &str, rev: &str, hash: Option<&str>) -> String {
    let mut hasher = Sha256::new();
    hasher.update(url.as_bytes());
    hasher.update([0]);
    hasher.update(rev.as_bytes());
    if let Some(h) = hash {
        hasher.update([0]);
        hasher.update(h.as_bytes());
    }
    hex::encode(&hasher.finalize()[..16])
}

fn check_digest(data: &[u8], expected: &str) -> Result<()> {
    let (algo, hex_val) = expected.split_once(':').with_context(|| {
        format!("invalid hash {expected:?}, use sha256:<hex>")
    })?;
    if algo != "sha256" {
        bail!("unsupported hash algorithm {algo} (only sha256)");
    }
    let actual = hex::encode(Sha256::digest(data));
    if actual != hex_val {
        bail!("sha256 mismatch: expected {hex_val}, got {actual}");
    }
    Ok(())
}

fn is_plain_tar(name: &str) -> bool {
    name.ends_with(".tar")
        && !name.ends_with(".tar.gz")
        && !name.ends_with(".tgz")
}

fn extract_archive(archive: &Path, dest: &Path) -> Result<()> {
    let name = archive.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        extract_tar_gz(archive, dest)
    } else if is_plain_tar(name) {
        extract_tar(archive, dest)
    } else if name.ends_with(".zip") {
        extract_zip(archive, dest)
    } else {
        let head = std::fs::read(archive).context("read archive")?;
        if head.starts_with(&[0x1f, 0x8b]) {
            extract_tar_gz(archive, dest)
        } else if head.starts_with(b"PK") {
            extract_zip(archive, dest)
        } else if head.len() > 262 {
            extract_tar(archive, dest)
        } else {
            bail!(
                "unsupported archive {}; use .tar.gz, .tar, or .zip",
                archive.display()
            );
        }
    }
}

fn extract_tar_gz(archive: &Path, dest: &Path) -> Result<()> {
    let file = File::open(archive).context("open archive")?;
    let dec = GzDecoder::new(file);
    let mut ar = Archive::new(dec);
    ar.unpack(dest).context("unpack tar.gz")?;
    strip_single_top_level_dir(dest)?;
    Ok(())
}

fn extract_tar(archive: &Path, dest: &Path) -> Result<()> {
    let file = File::open(archive).context("open archive")?;
    let mut ar = Archive::new(file);
    ar.unpack(dest).context("unpack tar")?;
    strip_single_top_level_dir(dest)?;
    Ok(())
}

fn extract_zip(archive: &Path, dest: &Path) -> Result<()> {
    let file = File::open(archive).context("open archive")?;
    let mut zip = ZipArchive::new(file).context("open zip")?;
    std::fs::create_dir_all(dest)?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).context("zip entry")?;
        let name = entry.enclosed_name().with_context(|| {
            format!("zip entry {:?} has unsafe path", entry.name())
        })?;
        let outpath = safe_join(dest, &name)?;
        if entry.is_dir() || entry.name().ends_with('/') {
            std::fs::create_dir_all(&outpath)?;
        } else {
            if let Some(p) = outpath.parent() {
                std::fs::create_dir_all(p)?;
            }
            let mut outfile = File::create(&outpath)?;
            copy(&mut entry, &mut outfile)?;
        }
    }
    strip_single_top_level_dir(dest)?;
    Ok(())
}

fn safe_join(base: &Path, rel: &Path) -> Result<PathBuf> {
    let joined = base.join(rel);
    let base = base.canonicalize().unwrap_or_else(|_| base.to_path_buf());
    let joined = joined.canonicalize().or_else(|_| {
        // file may not exist yet; normalize manually
        let mut norm = base.clone();
        for comp in rel.components() {
            match comp {
                Component::Normal(s) => norm.push(s),
                Component::ParentDir => {
                    norm.pop();
                }
                Component::CurDir => {}
                _ => bail!("unsafe path component in archive entry"),
            }
        }
        Ok(norm)
    })?;
    if !joined.starts_with(&base) {
        bail!("zip entry escapes destination: {}", rel.display());
    }
    Ok(joined)
}

fn strip_single_top_level_dir(dest: &Path) -> Result<()> {
    let mut entries = std::fs::read_dir(dest)?
        .filter_map(|e| e.ok())
        .collect::<Vec<_>>();
    if entries.len() != 1 || !entries[0].file_type()?.is_dir() {
        return Ok(());
    }
    let inner = entries.remove(0).path();
    for entry in std::fs::read_dir(&inner)? {
        let entry = entry?;
        let to = dest.join(entry.file_name());
        std::fs::rename(entry.path(), to)?;
    }
    std::fs::remove_dir_all(&inner)?;
    Ok(())
}

pub fn directory_fingerprint(path: &Path) -> Result<String> {
    let mut entries: Vec<PathBuf> = WalkDir::new(path)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(|e| e.path().to_path_buf())
        .collect();
    entries.sort();
    let mut hasher = Sha256::new();
    for p in entries {
        let rel = p.strip_prefix(path).unwrap_or(&p);
        hasher.update(rel.to_string_lossy().as_bytes());
        hasher.update([0]);
        let data = std::fs::read(&p)
            .with_context(|| format!("read {}", p.display()))?;
        hasher.update(&data);
    }
    Ok(hex::encode(hasher.finalize()))
}
