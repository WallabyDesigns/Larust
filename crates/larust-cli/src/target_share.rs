//! `xr target:share` - points this project's Cargo build output at a
//! shared, per-user directory other Larust projects can also use, so
//! Cargo's own build-fingerprint cache (hash of exact dependency version +
//! features + rustc version + target triple) reuses compiled artifacts
//! across independently-versioned projects instead of each one duplicating
//! the same compiled dependencies - a real, officially-supported Cargo use
//! case (a shared `target-dir`), not a hack. Opt-in and per-project
//! (`xr target:share`, run inside each project that should join the shared
//! cache) rather than a global `~/.cargo/config.toml` change, which would
//! silently affect every Rust project on the machine, Larust or not.
//!
//! Writes `[build] target-dir` into `<app_root>/.cargo/config.toml` -
//! `build_cache::target_dir` already knows to read this back (see that
//! module's own doc comment), so `xr clean`/the build-cache-size nudge
//! keep working correctly once a project opts in.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// Per-user, machine-wide - the same `LOCALAPPDATA`/`XDG_STATE_HOME`
/// convention `version_check::cache_path`/`dev_registry::registry_dir`
/// already establish, under its own trailing segment (this has nothing to
/// do with a running `xr dev` session or the version-check cache).
fn shared_target_dir() -> PathBuf {
    #[cfg(windows)]
    {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        base.join("larust").join("shared-target")
    }
    #[cfg(not(windows))]
    {
        let base = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
            })
            .unwrap_or_else(std::env::temp_dir);
        base.join("larust").join("shared-target")
    }
}

fn config_path(app_root: &Path) -> PathBuf {
    app_root.join(".cargo").join("config.toml")
}

/// Sets (or, with `undo`, unsets) this project's `.cargo/config.toml`
/// `[build] target-dir`. Preserves any other keys/tables already in the
/// file - this is a real Cargo config file, not something only `xr` ever
/// touches, so it's read, modified, and rewritten as structured TOML
/// rather than overwritten wholesale.
pub fn run(app_root: &Path, undo: bool) -> Result<()> {
    anyhow::ensure!(
        app_root.join("Cargo.toml").is_file(),
        "no Cargo.toml in the current directory - run `xr target:share` from inside a Larust app"
    );

    let config_path = config_path(app_root);

    if undo {
        return unset_target_dir(&config_path);
    }

    let shared = shared_target_dir();
    std::fs::create_dir_all(&shared).with_context(|| format!("creating {}", shared.display()))?;

    set_target_dir(&config_path, &shared)?;

    println!(
        "xr target:share: this project now builds into the shared cache at {} - run `xr \
         target:share` the same way in any other Larust project to join it. `xr target:share \
         --undo` reverts to a private target/ directory.",
        shared.display()
    );
    Ok(())
}

fn read_config(config_path: &Path) -> Result<toml::Value> {
    if !config_path.is_file() {
        return Ok(toml::Value::Table(Default::default()));
    }
    let contents = std::fs::read_to_string(config_path)
        .with_context(|| format!("reading {}", config_path.display()))?;
    contents
        .parse()
        .with_context(|| format!("parsing {} as TOML", config_path.display()))
}

fn write_config(config_path: &Path, doc: &toml::Value) -> Result<()> {
    if let Some(parent) = config_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let serialized = toml::to_string_pretty(doc)
        .with_context(|| format!("serializing {}", config_path.display()))?;
    std::fs::write(config_path, serialized)
        .with_context(|| format!("writing {}", config_path.display()))
}

fn set_target_dir(config_path: &Path, shared: &Path) -> Result<()> {
    let mut doc = read_config(config_path)?;
    let table = doc
        .as_table_mut()
        .context("expected a TOML document's root to be a table")?;
    let build = table
        .entry("build")
        .or_insert_with(|| toml::Value::Table(Default::default()));
    let build_table = build
        .as_table_mut()
        .context("expected [build] to be a table")?;
    build_table.insert(
        "target-dir".to_string(),
        toml::Value::String(shared.display().to_string()),
    );
    write_config(config_path, &doc)
}

/// Removes just `build.target-dir`, leaving any other keys in `[build]` or
/// the rest of the file alone - and removes the file entirely if that was
/// the only thing in it, so `--undo` doesn't leave an empty, pointless
/// `.cargo/config.toml` behind.
fn unset_target_dir(config_path: &Path) -> Result<()> {
    if !config_path.is_file() {
        println!(
            "xr target:share: already private (no {} to undo).",
            config_path.display()
        );
        return Ok(());
    }

    let mut doc = read_config(config_path)?;
    let table = doc
        .as_table_mut()
        .context("expected a TOML document's root to be a table")?;

    if let Some(build) = table.get_mut("build") {
        if let Some(build_table) = build.as_table_mut() {
            build_table.remove("target-dir");
            if build_table.is_empty() {
                table.remove("build");
            }
        }
    }

    if table.is_empty() {
        std::fs::remove_file(config_path)
            .with_context(|| format!("removing {}", config_path.display()))?;
    } else {
        write_config(config_path, &doc)?;
    }

    println!("xr target:share: reverted to a private target/ directory.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_target_dir_creates_a_fresh_config_file() {
        let dir = tempfile::tempdir().unwrap();
        let config = config_path(dir.path());
        set_target_dir(&config, Path::new("/shared/target")).unwrap();

        let doc = read_config(&config).unwrap();
        assert_eq!(
            doc.get("build")
                .unwrap()
                .get("target-dir")
                .unwrap()
                .as_str(),
            Some("/shared/target")
        );
    }

    #[test]
    fn set_target_dir_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let config = config_path(dir.path());
        set_target_dir(&config, Path::new("/shared/target")).unwrap();
        set_target_dir(&config, Path::new("/shared/target")).unwrap();

        let doc = read_config(&config).unwrap();
        let build_table = doc.get("build").unwrap().as_table().unwrap();
        assert_eq!(build_table.len(), 1);
    }

    #[test]
    fn set_target_dir_preserves_unrelated_existing_keys() {
        let dir = tempfile::tempdir().unwrap();
        let config = config_path(dir.path());
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        std::fs::write(&config, "[alias]\nb = \"build\"\n").unwrap();

        set_target_dir(&config, Path::new("/shared/target")).unwrap();

        let doc = read_config(&config).unwrap();
        assert_eq!(
            doc.get("alias").unwrap().get("b").unwrap().as_str(),
            Some("build")
        );
        assert_eq!(
            doc.get("build")
                .unwrap()
                .get("target-dir")
                .unwrap()
                .as_str(),
            Some("/shared/target")
        );
    }

    #[test]
    fn unset_target_dir_removes_just_the_one_key() {
        let dir = tempfile::tempdir().unwrap();
        let config = config_path(dir.path());
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        std::fs::write(
            &config,
            "[alias]\nb = \"build\"\n\n[build]\ntarget-dir = \"/shared/target\"\n",
        )
        .unwrap();

        unset_target_dir(&config).unwrap();

        let doc = read_config(&config).unwrap();
        assert!(doc.get("build").is_none());
        assert_eq!(
            doc.get("alias").unwrap().get("b").unwrap().as_str(),
            Some("build")
        );
    }

    #[test]
    fn unset_target_dir_removes_the_whole_file_when_nothing_else_was_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let config = config_path(dir.path());
        set_target_dir(&config, Path::new("/shared/target")).unwrap();

        unset_target_dir(&config).unwrap();

        assert!(!config.is_file());
    }

    #[test]
    fn unset_target_dir_is_a_no_op_when_there_is_no_config_file_at_all() {
        let dir = tempfile::tempdir().unwrap();
        let config = config_path(dir.path());
        unset_target_dir(&config).unwrap();
        assert!(!config.is_file());
    }
}
