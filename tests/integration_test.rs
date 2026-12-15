// SPDX-License-Identifier: GPL-3.0-or-later
//! Integration tests for sigmaos-packages-tools (AAA pattern).

use sigmaos_packages_tools::{DebPackageInfo, InstallPlan, PkgToolsError, PlanAction};
use std::path::PathBuf;

const CONTROL: &str = "Package: sigmaos-demo
Version: 1.2.3-1
Architecture: amd64
Depends: libc6 (>= 2.34), libfoo | libbar, adduser
Description: A demo package
 Extended description line.
";

fn deb_info() -> DebPackageInfo {
    DebPackageInfo::parse_control("/tmp/sigmaos-demo_1.2.3-1_amd64.deb", CONTROL).unwrap()
}

#[test]
fn parse_control_extracts_core_fields() {
    // Arrange & Act
    let info = deb_info();

    // Assert
    assert_eq!(info.package_name, "sigmaos-demo");
    assert_eq!(info.version, "1.2.3-1");
    assert_eq!(info.architecture, "amd64");
    assert!(info.description.starts_with("A demo package"));
}

#[test]
fn continuation_lines_extend_previous_field() {
    // Arrange & Act
    let info = deb_info();

    // Assert: the indented "Extended description" line is folded into Description
    assert!(info.description.contains('\n'));
    assert!(info.description.contains("Extended description line."));
}

#[test]
fn depends_field_splits_on_commas_and_newlines() {
    // Arrange & Act
    let info = deb_info();

    // Assert
    assert_eq!(info.dependencies.len(), 3);
    assert_eq!(info.dependencies[0], "libc6 (>= 2.34)");
    assert_eq!(info.dependencies[1], "libfoo | libbar");
    assert_eq!(info.dependencies[2], "adduser");
}

#[test]
fn missing_package_field_is_missing_control_field() {
    // Arrange
    let control = "Version: 1.0\nArchitecture: all\n";

    // Act
    let err = DebPackageInfo::parse_control("/tmp/x.deb", control).unwrap_err();

    // Assert
    assert_eq!(err, PkgToolsError::MissingControlField("Package".into()));
}

#[test]
fn missing_version_field_is_missing_control_field() {
    // Arrange
    let control = "Package: foo\n";

    // Act
    let err = DebPackageInfo::parse_control("/tmp/x.deb", control).unwrap_err();

    // Assert
    assert_eq!(err, PkgToolsError::MissingControlField("Version".into()));
}

#[test]
fn non_deb_extension_is_invalid_deb_file() {
    // Arrange & Act
    let err = DebPackageInfo::parse_control("/tmp/pkg.rpm", CONTROL).unwrap_err();

    // Assert
    assert!(matches!(err, PkgToolsError::InvalidDebFile(_)));
}

#[test]
fn architecture_defaults_to_all() {
    // Arrange
    let control = "Package: foo\nVersion: 1.0\n";

    // Act
    let info = DebPackageInfo::parse_control("/tmp/foo.deb", control).unwrap();

    // Assert
    assert_eq!(info.architecture, "all");
}

#[test]
fn satisfied_dependency_is_excluded_from_plan() {
    // Arrange
    let info = deb_info();
    let installed = vec!["libc6".to_string(), "adduser".to_string()];

    // Act
    let plan = InstallPlan::build(&info, &installed);

    // Assert: libc6 and adduser satisfied; libfoo|libbar alternative unsatisfied
    // -> only libfoo step + the local install step
    assert_eq!(plan.step_count(), 2);
    assert_eq!(plan.steps[0].package, "libfoo");
    assert_eq!(
        plan.steps[0].action,
        PlanAction::DownloadAndInstallDependency
    );
    assert_eq!(plan.steps[1].package, "sigmaos-demo");
    assert_eq!(plan.steps[1].action, PlanAction::InstallLocal);
}

#[test]
fn alternative_satisfied_by_second_option() {
    // Arrange: libbar (second alternative) is installed
    let info = deb_info();
    let installed = vec!["libbar".to_string()];

    // Act
    let plan = InstallPlan::build(&info, &installed);

    // Assert: only libc6, adduser, and local remain -> 3 steps, no libfoo/libbar
    let dep_pkgs: Vec<&str> = plan
        .steps
        .iter()
        .filter(|s| s.action == PlanAction::DownloadAndInstallDependency)
        .map(|s| s.package.as_str())
        .collect();
    assert_eq!(dep_pkgs, vec!["libc6", "adduser"]);
}

#[test]
fn version_constraints_are_stripped_from_plan_names() {
    // Arrange
    let control = "Package: p\nVersion: 1\nDepends: libx (>= 2.0) [amd64], liby:any\n";
    let info = DebPackageInfo::parse_control(PathBuf::from("/tmp/p.deb"), control).unwrap();

    // Act
    let plan = InstallPlan::build(&info, &[]);

    // Assert
    assert_eq!(plan.steps[0].package, "libx");
    assert_eq!(plan.steps[1].package, "liby");
}

#[test]
fn plan_target_package_matches_deb_name() {
    // Arrange & Act
    let plan = InstallPlan::build(&deb_info(), &[]);

    // Assert
    assert_eq!(plan.target_package, "sigmaos-demo");
    // local install step is always last
    assert_eq!(plan.steps.last().unwrap().action, PlanAction::InstallLocal);
}
