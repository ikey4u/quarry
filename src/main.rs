use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};
use quarry::{
    config::{is_full_git_sha, Dependency, SourceKind},
    deps, init, patch,
    project::Project,
    remove, sync,
};

const WORKFLOW_HELP: &str = r#"Workflow example:

  # Start a new project
  quarry init --name my-app
  quarry add libfoo --git https://github.com/org/libfoo.git --rev v1.0.0
  quarry sync

  # Commit Quarry.toml and patches/ (not .quarry/)
  git add Quarry.toml patches/ .gitignore

  # Change vendored source -> refresh patches
  quarry edit libfoo
  $EDITOR .quarry/deps/libfoo/...
  quarry patch libfoo

  # Upgrade upstream and replay patches
  quarry bump libfoo --rev v2.0.0
  # if conflicts: fix under .quarry/deps/libfoo, then:
  quarry patch libfoo

  # CI / fresh machine
  quarry sync
  quarry verify

  # Rebuild materialized deps from manifest only
  rm -rf .quarry && quarry sync

See docs/DESIGN.md for full details."#;

#[derive(Parser)]
#[command(
    name = "quarry",
    version,
    about = "Manifest-driven source dependencies",
    after_help = WORKFLOW_HELP
)]
struct Cli {
    /// Run as if started in PATH (project root discovery).
    #[arg(short = 'C', global = true, value_name = "PATH")]
    directory: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Create a new Quarry.toml in the current directory.
    Init {
        #[arg(long)]
        name: Option<String>,
    },
    /// Materialize all dependencies (recursive).
    Sync {
        /// Sync only this dependency (and its nested tree).
        name: Option<String>,
        /// Continue syncing other deps if one fails.
        #[arg(long, default_value_t = false)]
        continue_on_error: bool,
    },
    /// Add a dependency to Quarry.toml (supports nested id like parent/child).
    Add {
        name: String,
        #[arg(long, group = "source")]
        git: Option<String>,
        #[arg(long, group = "source")]
        url: Option<String>,
        #[arg(long)]
        rev: String,
        #[arg(long)]
        hash: Option<String>,
        #[arg(long, default_value_t = false)]
        shallow: bool,
    },
    /// Remove a dependency from Quarry.toml.
    Remove {
        name: String,
        #[arg(long, default_value_t = false)]
        patches: bool,
    },
    /// Prepare a dependency checkout for local edits.
    Edit { name: String },
    /// Generate git-diff patches from local edits.
    Patch { name: String },
    /// Show uncommitted changes relative to edit baseline or pinned rev.
    Diff { name: String },
    /// Pin current HEAD (or manifest rev with --manifest-rev) to Quarry.toml.
    Pin {
        name: String,
        /// Resolve the `rev` field (tag/branch) to a SHA instead of using HEAD.
        #[arg(long)]
        manifest_rev: bool,
    },
    /// Update rev and re-apply patches.
    Bump {
        name: String,
        #[arg(long)]
        rev: String,
    },
    /// Re-fetch and re-apply patches for one dependency.
    Update {
        name: String,
        #[arg(long)]
        rev: Option<String>,
    },
    /// Show sync state for all dependencies.
    Status,
    /// Ensure checkouts match manifest + patches (CI).
    Verify,
    /// Remove .quarry materialized trees (keep cache with --cache).
    Clean {
        #[arg(long, default_value_t = false)]
        cache: bool,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let cwd = cli
        .directory
        .unwrap_or_else(|| std::env::current_dir().expect("cwd"));

    match cli.command {
        Commands::Init { name } => init::init_project(&cwd, name.as_deref()),
        _ => {
            let project = Project::discover(&cwd)?;
            run_command(project, cli.command)
        }
    }
}

fn run_command(project: Project, command: Commands) -> Result<()> {
    match command {
        Commands::Init { .. } => unreachable!(),
        Commands::Sync {
            name,
            continue_on_error,
        } => sync::sync_all(&project, name.as_deref(), continue_on_error),
        Commands::Add {
            name,
            git,
            url,
            rev,
            hash,
            shallow,
        } => cmd_add(
            &project,
            &name,
            git.as_deref(),
            url.as_deref(),
            &rev,
            hash,
            shallow,
        ),
        Commands::Remove { name, patches } => {
            remove::remove_dep(&project, &name, patches)
        }
        Commands::Edit { name } => patch::prepare_edit(&project, &name),
        Commands::Patch { name } => patch::generate_patch(&project, &name),
        Commands::Diff { name } => patch::show_diff(&project, &name),
        Commands::Pin { name, manifest_rev } => {
            patch::pin_dependency(&project, &name, manifest_rev)
        }
        Commands::Bump { name, rev } => sync::bump_dep(&project, &name, &rev),
        Commands::Update { name, rev } => {
            sync::update::update_dep(&project, &name, rev.as_deref())
        }
        Commands::Status => sync::status::print(&project),
        Commands::Verify => sync::verify_project(&project),
        Commands::Clean { cache } => cmd_clean(&project, cache),
    }
}

fn cmd_add(
    project: &Project,
    name: &str,
    git_url: Option<&str>,
    archive_url: Option<&str>,
    rev: &str,
    hash: Option<String>,
    shallow: bool,
) -> Result<()> {
    let (source, kind) = match (git_url, archive_url) {
        (Some(url), None) => {
            (format!("git+{url}"), SourceKind::Git(url.to_string()))
        }
        (None, Some(url)) => {
            (url.to_string(), SourceKind::Archive(url.to_string()))
        }
        (Some(_), Some(_)) => {
            anyhow::bail!("specify only one of --git or --url")
        }
        (None, None) => {
            anyhow::bail!("specify --git <url> or --url <archive-url>")
        }
    };

    let dep = Dependency {
        source,
        rev: rev.to_string(),
        shallow,
        hash,
        patches: Vec::new(),
    };

    deps::insert_dependency(
        &project.manifest_path,
        &project.quarry_dir(),
        name,
        dep,
    )?;
    println!("added {name} to Quarry.toml");

    let project = Project::discover(&project.root)?;
    sync::sync_all(&project, Some(name), false)?;

    if matches!(kind, SourceKind::Git(_)) && !is_full_git_sha(rev) {
        let project = Project::discover(&project.root)?;
        patch::pin_dependency(&project, name, true)?;
    }

    Ok(())
}

fn cmd_clean(project: &Project, keep_cache: bool) -> Result<()> {
    let quarry = project.quarry_dir();
    if !quarry.exists() {
        println!("nothing to clean");
        return Ok(());
    }
    if keep_cache {
        for sub in ["deps", "meta", "edit", "sync.lock"] {
            let p = quarry.join(sub);
            if p.exists() {
                if p.is_dir() {
                    std::fs::remove_dir_all(&p)?;
                } else {
                    std::fs::remove_file(&p)?;
                }
            }
        }
        println!("removed deps/meta/edit under {}", quarry.display());
    } else {
        std::fs::remove_dir_all(&quarry)?;
        println!("removed {}", quarry.display());
    }
    Ok(())
}
