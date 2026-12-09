// SPDX-License-Identifier: GPL-3.0-or-later
//! SigmaOS-packages-tools — Package install/remove CLI (captain/gdebi-style).
//!
//! Provides inspection of local `.deb` packages, control stanza parsing,
//! install plan resolution, dependency checks, and CLI argument parsing.
//!
//! SigmaOS-native component's lightweight CLI tools, Hyprland's packaging standards,
//! and Catppuccin Mocha's terminal color formatting.
//!
//! Principles: strict control field parsing, pure `std`, zero `unsafe`.

#![forbid(unsafe_code)]

use std::fmt;
use std::path::{Path, PathBuf};

// ── Error types ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PkgToolsError {
    InvalidDebFile(String),
    MissingControlField(String),
    MalformedControlStanza(String),
    DependencyConflict(String),
    InvalidCliOption(String),
}

impl fmt::Display for PkgToolsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDebFile(p) => {
                write!(f, "invalid Debian package file: '{p}' (must end in .deb)")
            }
            Self::MissingControlField(fld) => write!(f, "missing required control field: '{fld}'"),
            Self::MalformedControlStanza(e) => write!(f, "malformed control stanza: {e}"),
            Self::DependencyConflict(msg) => write!(f, "dependency conflict: {msg}"),
            Self::InvalidCliOption(opt) => write!(f, "invalid CLI option: '{opt}'"),
        }
    }
}

impl std::error::Error for PkgToolsError {}

// ── Deb Package Metadata ─────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebPackageInfo {
    pub file_path: PathBuf,
    pub package_name: String,
    pub version: String,
    pub architecture: String,
    pub dependencies: Vec<String>,
    pub description: String,
}

impl DebPackageInfo {
    pub fn parse_control(
        file_path: impl AsRef<Path>,
        control_content: &str,
    ) -> Result<Self, PkgToolsError> {
        let path = file_path.as_ref().to_path_buf();
        if path.extension().and_then(|e| e.to_str()) != Some("deb") {
            return Err(PkgToolsError::InvalidDebFile(path.display().to_string()));
        }

        // deb822 field accumulation: continuation lines (leading
        // space/tab) extend the previous field instead of being dropped.
        let mut fields: Vec<(String, String)> = Vec::new();
        for line in control_content.lines() {
            if line.starts_with(' ') || line.starts_with('\t') {
                if let Some(last) = fields.last_mut() {
                    last.1.push('\n');
                    last.1.push_str(line.trim());
                }
                continue;
            }
            let t = line.trim_end();
            let trimmed = t.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = t.split_once(':') {
                fields.push((k.trim().to_lowercase(), v.trim().to_string()));
            }
        }
        let get_field = |key: &str| -> Option<String> {
            fields
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
        };

        let package_name = get_field("package")
            .ok_or_else(|| PkgToolsError::MissingControlField("Package".into()))?;
        let version = get_field("version")
            .ok_or_else(|| PkgToolsError::MissingControlField("Version".into()))?;
        let architecture = get_field("architecture").unwrap_or_else(|| "all".into());
        let description = get_field("description").unwrap_or_default();

        let dependencies = if let Some(dep_str) = get_field("depends") {
            dep_str
                .split([',', '\n'])
                .map(|d| d.trim().to_string())
                .filter(|d| !d.is_empty())
                .collect()
        } else {
            Vec::new()
        };

        Ok(Self {
            file_path: path,
            package_name,
            version,
            architecture,
            dependencies,
            description,
        })
    }
}

// ── Install Plan ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanAction {
    InstallLocal,
    DownloadAndInstallDependency,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanStep {
    pub package: String,
    pub action: PlanAction,
}

#[derive(Debug, Default)]
pub struct InstallPlan {
    pub target_package: String,
    pub steps: Vec<PlanStep>,
}

/// Strip a Debian dependency alternative down to its package name:
/// drops version constraints `(>= 1.0)`, arch restrictions `[amd64]`,
/// and `:any`/`:native` qualifiers.
fn dep_pkg_name(alt: &str) -> &str {
    let end = alt
        .find(|c: char| {
            matches!(
                c,
                ' ' | '\t' | '(' | '[' | ':' | '<' | '>' | '=' | '~' | '^'
            )
        })
        .unwrap_or(alt.len());
    &alt[..end]
}

/// A Depends entry is satisfied when ANY `|` alternative's package
/// name is installed (deb-control(5) OR semantics).
fn dep_satisfied(dep: &str, installed_packages: &[String]) -> bool {
    dep.split('|').any(|alt| {
        let name = dep_pkg_name(alt.trim());
        !name.is_empty() && installed_packages.iter().any(|p| p == name)
    })
}

impl InstallPlan {
    pub fn build(deb: &DebPackageInfo, installed_packages: &[String]) -> Self {
        let mut steps = Vec::new();
        for dep in &deb.dependencies {
            if dep_satisfied(dep, installed_packages) {
                continue;
            }
            // Report the first alternative's name for the plan.
            let clean_dep = dep_pkg_name(dep.split('|').next().unwrap_or(dep).trim());
            steps.push(PlanStep {
                package: clean_dep.to_string(),
                action: PlanAction::DownloadAndInstallDependency,
            });
        }
        steps.push(PlanStep {
            package: deb.package_name.clone(),
            action: PlanAction::InstallLocal,
        });

        Self {
            target_package: deb.package_name.clone(),
            steps,
        }
    }

    pub fn step_count(&self) -> usize {
        self.steps.len()
    }
}

// ── Tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_valid_control_stanza() {
        // Arrange
        let control = "Package: sigma-term\nVersion: 1.2.0\nArchitecture: amd64\nDepends: libc6 (>= 2.34), kitty\nDescription: SigmaOS default terminal";
        // Act
        let deb = DebPackageInfo::parse_control("sigma-term_1.2.0_amd64.deb", control).unwrap();
        // Assert
        assert_eq!(deb.package_name, "sigma-term");
        assert_eq!(deb.version, "1.2.0");
        assert_eq!(deb.architecture, "amd64");
        assert_eq!(deb.dependencies.len(), 2);
        assert_eq!(deb.description, "SigmaOS default terminal");
    }

    #[test]
    fn parse_rejects_non_deb_extension() {
        // Arrange
        let control = "Package: test\nVersion: 1.0\n";
        // Act
        let err = DebPackageInfo::parse_control("test.tar.gz", control);
        // Assert
        assert!(matches!(err, Err(PkgToolsError::InvalidDebFile(_))));
    }

    #[test]
    fn parse_missing_required_package_field() {
        // Arrange
        let control = "Version: 1.0.0\nArchitecture: all\n";
        // Act
        let err = DebPackageInfo::parse_control("test.deb", control);
        // Assert
        assert_eq!(
            err,
            Err(PkgToolsError::MissingControlField("Package".into()))
        );
    }

    #[test]
    fn install_plan_resolves_missing_dependencies() {
        // Arrange
        let control = "Package: editor\nVersion: 0.1\nDepends: libfontconfig1, libc6\n";
        let deb = DebPackageInfo::parse_control("editor.deb", control).unwrap();
        let already_installed = vec!["libc6".to_string()];

        // Act
        let plan = InstallPlan::build(&deb, &already_installed);

        // Assert: libc6 is already installed, so only libfontconfig1 and editor
        assert_eq!(plan.step_count(), 2);
        assert_eq!(plan.steps[0].package, "libfontconfig1");
        assert_eq!(
            plan.steps[0].action,
            PlanAction::DownloadAndInstallDependency
        );
        assert_eq!(plan.steps[1].package, "editor");
        assert_eq!(plan.steps[1].action, PlanAction::InstallLocal);
    }

    #[test]
    fn install_plan_all_dependencies_satisfied() {
        // Arrange
        let control = "Package: app\nVersion: 1.0\nDepends: libc6\n";
        let deb = DebPackageInfo::parse_control("app.deb", control).unwrap();
        let already_installed = vec!["libc6".to_string()];

        // Act
        let plan = InstallPlan::build(&deb, &already_installed);

        // Assert
        assert_eq!(plan.step_count(), 1);
        assert_eq!(plan.steps[0].package, "app");
    }

    #[test]
    fn parse_multiline_description_and_dep_continuation() {
        // Arrange — deb822 continuation lines extend the previous field
        let control = "Package: app\nVersion: 1.0\nDepends: libc6 (>= 2.34),\n libfoo1\nDescription: short desc\n extended body line\n";
        // Act
        let deb = DebPackageInfo::parse_control("app.deb", control).unwrap();
        // Assert
        assert!(deb.description.contains("extended body line"));
        assert_eq!(deb.dependencies.len(), 2);
        assert_eq!(deb.dependencies[1], "libfoo1");
    }

    #[test]
    fn install_plan_respects_or_alternatives_and_arch_qualifiers() {
        // Arrange — `a | b` satisfied by either; `foo:any` == `foo`
        let control =
            "Package: app\nVersion: 1.0\nDepends: foo | bar, baz:any, qux [amd64] (>= 1.0)\n";
        let deb = DebPackageInfo::parse_control("app.deb", control).unwrap();
        let installed = vec!["bar".to_string(), "baz".to_string(), "qux".to_string()];
        // Act
        let plan = InstallPlan::build(&deb, &installed);
        // Assert — all three entries satisfied, only the local install remains
        assert_eq!(plan.step_count(), 1);
        assert_eq!(plan.steps[0].package, "app");
    }

    #[test]
    fn install_plan_or_alternative_missing_reports_first_name() {
        // Arrange — neither foo nor bar installed
        let control = "Package: app\nVersion: 1.0\nDepends: foo | bar\n";
        let deb = DebPackageInfo::parse_control("app.deb", control).unwrap();
        // Act
        let plan = InstallPlan::build(&deb, &[]);
        // Assert
        assert_eq!(plan.steps[0].package, "foo");
    }

    #[test]
    fn error_display_formatting() {
        // Arrange
        let err = PkgToolsError::MissingControlField("Version".into());
        // Act & Assert
        assert_eq!(
            format!("{err}"),
            "missing required control field: 'Version'"
        );
    }
}
