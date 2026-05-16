use std::fs;

use anyhow::Result;

use crate::{
    deps::{leaf_name, remove_dep_from_manifest},
    patches::clear_manifest_patches,
    project::Project,
};

pub fn remove_dep(
    project: &Project,
    id: &str,
    remove_patch_files: bool,
) -> Result<()> {
    let resolved = project.resolve(id)?;

    remove_dep_from_manifest(&resolved.manifest_path, leaf_name(id))?;
    clear_manifest_patches(&resolved.manifest_path, leaf_name(id))?;

    if resolved.dest.exists() {
        if resolved.dest.is_dir() {
            fs::remove_dir_all(&resolved.dest)?;
        } else {
            fs::remove_file(&resolved.dest)?;
        }
    }

    let meta = crate::project::meta_path(&project.quarry_dir(), id);
    if meta.is_file() {
        fs::remove_file(&meta)?;
    }

    let edit = crate::project::edit_marker_path(&project.quarry_dir(), id);
    if edit.is_file() {
        fs::remove_file(&edit)?;
    }

    if remove_patch_files {
        let patch_dir = project
            .patches_dir()
            .join(id.replace('/', std::path::MAIN_SEPARATOR_STR));
        if patch_dir.exists() {
            fs::remove_dir_all(&patch_dir)?;
        }
    }

    println!("removed {id}");
    Ok(())
}
