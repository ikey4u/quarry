use std::{fs, path::Path};

use anyhow::Result;

use crate::config::Manifest;

pub fn init_project(path: &Path, name: Option<&str>) -> Result<()> {
    let root = if path.join("Quarry.toml").is_file() {
        anyhow::bail!("Quarry.toml already exists in {}", path.display());
    } else {
        path.to_path_buf()
    };

    let project_name = name
        .map(|s| s.to_string())
        .or_else(|| {
            root.file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "my-project".into());

    let manifest = Manifest::new_project(&project_name);
    manifest.save(&root.join("Quarry.toml"))?;

    let patches = root.join(&manifest.project.patches_dir);
    fs::create_dir_all(&patches)?;
    let keep = patches.join(".gitkeep");
    if !keep.exists() {
        fs::write(&keep, "")?;
    }

    ensure_gitignore(&root, &manifest.project.quarry_dir)?;

    println!("initialized Quarry project in {}", root.display());
    Ok(())
}

fn ensure_gitignore(root: &Path, quarry_dir: &str) -> Result<()> {
    let gitignore = root.join(".gitignore");
    let entry = format!("{quarry_dir}/");
    if gitignore.is_file() {
        let content = fs::read_to_string(&gitignore)?;
        if content
            .lines()
            .any(|l| l.trim() == quarry_dir || l.trim() == &entry)
        {
            return Ok(());
        }
        let mut new_content = content;
        if !new_content.ends_with('\n') {
            new_content.push('\n');
        }
        new_content.push_str(&entry);
        new_content.push('\n');
        fs::write(&gitignore, new_content)?;
    } else {
        fs::write(&gitignore, format!("{entry}\n"))?;
    }
    Ok(())
}
