//! The Flutter application being built.

use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::cli::RustPlatform;

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum RustShell {
    Legacy(bool),
    Platforms(BTreeMap<RustPlatform, bool>),
}

impl Default for RustShell {
    fn default() -> Self {
        Self::Legacy(false)
    }
}

#[derive(Deserialize)]
struct Pubspec {
    name: String,
    #[serde(rename = "rust-shell", default)]
    rust_shell: RustShell,
}

#[derive(Debug, Clone)]
pub struct Project {
    pub dir: PathBuf,
    pub name: String,
    pub rust_shell: RustShell,
}

impl Project {
    pub fn load(dir: &Path) -> Result<Self> {
        let pubspec_path = dir.join("pubspec.yaml");
        let text = fs::read_to_string(&pubspec_path)
            .with_context(|| format!("cannot read {}", pubspec_path.display()))?;
        let pubspec: Pubspec = serde_norway::from_str(&text)
            .with_context(|| format!("invalid {}", pubspec_path.display()))?;
        Ok(Self {
            dir: dir.to_owned(),
            name: pubspec.name,
            rust_shell: pubspec.rust_shell,
        })
    }

    /// Finds the project containing the current directory.
    pub fn discover() -> Result<Self> {
        let start = env::current_dir()?;
        for dir in start.ancestors() {
            if dir.join("pubspec.yaml").is_file() {
                return Self::load(dir);
            }
        }
        bail!(
            "no pubspec.yaml found in {} or any parent directory",
            start.display()
        )
    }

    pub fn rust_shell_enabled(&self, platform: RustPlatform) -> bool {
        match &self.rust_shell {
            RustShell::Legacy(enabled) => *enabled,
            RustShell::Platforms(platforms) => platforms.get(&platform) == Some(&true),
        }
    }

    pub fn require_rust_shell(&self, platform: RustPlatform) -> Result<()> {
        if matches!(self.rust_shell, RustShell::Legacy(false))
            || !self.runner_dir().join("Cargo.toml").is_file()
        {
            bail!(
                "{} is not a Rust-shell project. Run `rlutter create` (in a new directory, or \
                 an existing Flutter project) to add the Rust shell.",
                self.name
            );
        }
        self.require_platform(platform)
    }

    pub fn require_platform(&self, platform: RustPlatform) -> Result<()> {
        if !self.rust_shell_enabled(platform) {
            bail!(
                "the Rust shell is not enabled for {} in pubspec.yaml; set `{}: true` under `rust-shell`",
                platform.name(),
                platform.name()
            );
        }
        Ok(())
    }

    pub fn runner_dir(&self) -> PathBuf {
        self.dir.join("runner-rs")
    }

    pub fn flutter_rs_dir(&self) -> PathBuf {
        self.dir.join(".dart_tool").join("flutter_rs")
    }

    pub fn sdk_dir(&self) -> PathBuf {
        self.flutter_rs_dir().join("sdk")
    }

    /// Where rlutter writes its build outputs.
    pub fn build_dir(&self) -> PathBuf {
        self.dir.join("build").join("rlutter")
    }

    pub fn package_config(&self) -> PathBuf {
        self.dir.join(".dart_tool").join("package_config.json")
    }

    pub fn package_graph(&self) -> PathBuf {
        self.dir.join(".dart_tool").join("package_graph.json")
    }
}

/// Inserts a platform map after the top-level `name:` line, keeping the
/// rest of the file (comments, ordering) untouched. Returns `None` if the key
/// is already present.
pub fn enable_rust_shell_in_pubspec(
    pubspec: &str,
    platforms: &[RustPlatform],
) -> Result<Option<String>> {
    if pubspec.lines().any(|l| l.starts_with("rust-shell:")) {
        return Ok(None);
    }
    let mut out = String::with_capacity(pubspec.len() + 24);
    let mut inserted = false;
    for line in pubspec.split_inclusive('\n') {
        out.push_str(line);
        if !inserted && line.starts_with("name:") {
            if !line.ends_with('\n') {
                out.push('\n');
            }
            out.push_str("rust-shell:\n");
            for platform in platforms
                .iter()
                .copied()
                .collect::<std::collections::BTreeSet<_>>()
            {
                out.push_str(&format!("  {}: true\n", platform.name()));
            }
            inserted = true;
        }
    }
    if !inserted {
        bail!("pubspec.yaml has no top-level `name:`");
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::testing::tempdir;

    #[test]
    fn loads_name_and_rust_shell_flag() {
        let dir = tempdir("project_load");
        fs::write(
            dir.join("pubspec.yaml"),
            "name: demo\nrust-shell: true\nflutter:\n  uses-material-design: true\n",
        )
        .unwrap();
        let project = Project::load(&dir).unwrap();
        assert_eq!(project.name, "demo");
        assert!(project.rust_shell_enabled(RustPlatform::Linux));
        assert!(project.rust_shell_enabled(RustPlatform::Android));
        assert!(
            project.require_rust_shell(RustPlatform::Linux).is_err(),
            "runner-rs/Cargo.toml is missing"
        );
    }

    #[test]
    fn flag_defaults_to_false() {
        let dir = tempdir("project_default");
        fs::write(dir.join("pubspec.yaml"), "name: demo\n").unwrap();
        assert!(
            !Project::load(&dir)
                .unwrap()
                .rust_shell_enabled(RustPlatform::Linux)
        );
    }

    #[test]
    fn platform_map_enables_only_explicit_true_entries() {
        let dir = tempdir("project_platforms");
        fs::write(
            dir.join("pubspec.yaml"),
            "name: demo\nrust-shell:\n  linux: true\n  windows: false\n  android: true\n",
        )
        .unwrap();
        fs::create_dir(dir.join("runner-rs")).unwrap();
        fs::write(dir.join("runner-rs/Cargo.toml"), "").unwrap();
        let project = Project::load(&dir).unwrap();
        assert!(project.require_rust_shell(RustPlatform::Linux).is_ok());
        assert!(project.require_rust_shell(RustPlatform::Android).is_ok());
        assert!(!project.rust_shell_enabled(RustPlatform::Macos));
        assert!(!project.rust_shell_enabled(RustPlatform::Windows));
    }

    #[test]
    fn pubspec_patch_inserts_after_name_and_is_idempotent() {
        let original = "# header\nname: demo\ndescription: x\n";
        let platforms = [
            RustPlatform::Linux,
            RustPlatform::Android,
            RustPlatform::Linux,
        ];
        let patched = enable_rust_shell_in_pubspec(original, &platforms)
            .unwrap()
            .unwrap();
        assert_eq!(
            patched,
            "# header\nname: demo\nrust-shell:\n  linux: true\n  android: true\ndescription: x\n"
        );
        assert!(
            enable_rust_shell_in_pubspec(&patched, &platforms)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn pubspec_patch_handles_missing_trailing_newline() {
        let patched = enable_rust_shell_in_pubspec("name: demo", &[RustPlatform::Macos])
            .unwrap()
            .unwrap();
        assert_eq!(patched, "name: demo\nrust-shell:\n  macos: true\n");
    }
}
