//! SigmaOS-packages-tools — inspect `.deb` packages and plan installs.
//!
//! `packages-tools inspect <file.deb> [--status PATH]` extracts the
//! control stanza via sigmaos-dpkg, prints package metadata, and shows
//! the install plan (local install + missing dependencies) against the
//! dpkg status database (`/var/lib/dpkg/status` by default).

use std::path::PathBuf;
use std::process::ExitCode;

use sigmaos_dpkg::{DebArchive, StatusDb};
use sigmaos_packages_tools::{DebPackageInfo, InstallPlan};

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("packages-tools: {msg}");
    ExitCode::FAILURE
}

const USAGE: &str = "usage: packages-tools inspect <file.deb> [--status PATH]\n\
         \n\
         Extracts control metadata from a .deb and prints the install\n\
         plan against the dpkg status database.";

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

fn help() -> ! {
    println!("{USAGE}");
    std::process::exit(0);
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        help();
    }
    let (cmd, rest) = match args.split_first() {
        Some((c, r)) => (c.as_str(), r),
        None => usage(),
    };
    if cmd != "inspect" {
        usage();
    }
    let mut deb_path: Option<PathBuf> = None;
    let mut status_path = std::env::var("SIGMAOS_DPKG_STATUS")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/var/lib/dpkg/status"));
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--status" => {
                i += 1;
                match rest.get(i) {
                    Some(p) => status_path = PathBuf::from(p),
                    None => usage(),
                }
            }
            a if a.starts_with('-') => {
                eprintln!("packages-tools: unknown option: {a}");
                usage();
            }
            a => {
                if deb_path.is_some() {
                    usage();
                }
                deb_path = Some(PathBuf::from(a));
            }
        }
        i += 1;
    }
    let deb_path = match deb_path {
        Some(p) => p,
        None => usage(),
    };

    let bytes = match std::fs::read(&deb_path) {
        Ok(b) => b,
        Err(e) => return fail(format!("cannot read {}: {e}", deb_path.display())),
    };
    let archive = match DebArchive::parse(&bytes) {
        Ok(a) => a,
        Err(e) => return fail(format!("{}: {e}", deb_path.display())),
    };
    let control = match archive.control() {
        Ok(c) => c,
        Err(e) => return fail(format!("{}: {e}", deb_path.display())),
    };
    let get = |k: &str| control.get(k).unwrap_or("").to_string();
    let info = DebPackageInfo {
        file_path: deb_path.clone(),
        package_name: control
            .package()
            .map_err(|e| e.to_string())
            .unwrap_or_default()
            .to_string(),
        version: control.version().map(|v| v.to_string()).unwrap_or_default(),
        architecture: get("Architecture"),
        dependencies: get("Depends")
            .split(',')
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty())
            .collect(),
        description: get("Description"),
    };

    println!("Package: {}", info.package_name);
    println!("Version: {}", info.version);
    println!("Architecture: {}", info.architecture);
    if !info.dependencies.is_empty() {
        println!("Depends: {}", info.dependencies.join(", "));
    }
    if !info.description.is_empty() {
        println!(
            "Description: {}",
            info.description.lines().next().unwrap_or("")
        );
    }

    let installed: Vec<String> = match StatusDb::load_status_file(&status_path) {
        Ok(db) => db.package_names().into_iter().map(String::from).collect(),
        Err(e) => {
            eprintln!(
                "packages-tools: warning: cannot load {}: {e}",
                status_path.display()
            );
            Vec::new()
        }
    };
    let plan = InstallPlan::build(&info, &installed);
    println!("\nInstall plan ({} steps):", plan.step_count());
    for step in &plan.steps {
        let action = match step.action {
            sigmaos_packages_tools::PlanAction::InstallLocal => "install local",
            sigmaos_packages_tools::PlanAction::DownloadAndInstallDependency => "fetch dependency",
        };
        println!("  {}: {}", action, step.package);
    }
    ExitCode::SUCCESS
}
