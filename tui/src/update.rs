use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

const HELP: &str = "\
  ox update          update ox through its installer
  ox update --check  show whether an update is available";

enum Origin {
    ProductSet,
    OpenClisPackage,
    LocalBuild(PathBuf),
}

fn openclis_home() -> Option<PathBuf> {
    env::var_os("OPENCLIS_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| ox_protocol::paths::home_directory().map(|home| home.join(".openclis")))
}

fn openclis_bin() -> PathBuf {
    if let Some(bin) = env::var_os("OPENCLIS_BIN").filter(|value| !value.is_empty()) {
        return PathBuf::from(bin);
    }
    let name = format!("openclis{}", env::consts::EXE_SUFFIX);
    if let Some(root) = openclis_home() {
        let path = root.join("bin").join(&name);
        if path.is_file() {
            return path;
        }
    }
    PathBuf::from(name)
}

fn under(path: &Path, segments: &[&str]) -> bool {
    let parts: Vec<_> = path.components().map(|c| c.as_os_str()).collect();
    parts.windows(segments.len()).any(|window| {
        window
            .iter()
            .zip(segments)
            .all(|(actual, expected)| actual.to_str().is_some_and(|s| s.eq_ignore_ascii_case(expected)))
    })
}

fn detect_origin() -> Result<Origin, String> {
    if env::var_os("OPENCLIS_PRODUCT_RELEASE").is_some_and(|value| !value.is_empty()) {
        return Ok(Origin::ProductSet);
    }
    let exe = crate::product_exe().map_err(|error| format!("cannot locate ox executable: {error}"))?;
    let resolved = std::fs::canonicalize(&exe).unwrap_or_else(|_| exe.clone());
    if under(&exe, &["product-sets", "ox-ui"]) || under(&resolved, &["product-sets", "ox-ui"]) {
        return Ok(Origin::ProductSet);
    }
    if under(&exe, &[".openclis", "versions", "ox"]) || under(&resolved, &[".openclis", "versions", "ox"]) {
        return Ok(Origin::OpenClisPackage);
    }
    if let Some(home) = env::var_os("OPENCLIS_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
    {
        let versions = std::fs::canonicalize(home.join("versions")).unwrap_or_else(|_| home.join("versions"));
        if resolved.starts_with(&versions) {
            return Ok(Origin::OpenClisPackage);
        }
        let product_set = std::fs::canonicalize(home.join("product-sets").join("ox-ui"))
            .unwrap_or_else(|_| home.join("product-sets").join("ox-ui"));
        if resolved.starts_with(&product_set) {
            return Ok(Origin::ProductSet);
        }
    }
    Ok(Origin::LocalBuild(resolved))
}

fn has_installed_runtime() -> bool {
    openclis_home().is_some_and(|root| root.join("versions").join("ox-runtime").is_dir())
}

pub(crate) fn run(args: &[String]) -> i32 {
    let check = match args {
        [] => false,
        [flag] if flag == "--check" => true,
        [flag] if matches!(flag.as_str(), "-h" | "--help") => {
            println!("{HELP}");
            return 0;
        }
        [other, ..] => {
            eprintln!("ox update: unknown argument: {other}\n{HELP}");
            return 2;
        }
    };
    let origin = match detect_origin() {
        Ok(origin) => origin,
        Err(error) => {
            eprintln!("ox update: {error}");
            return 1;
        }
    };
    let with_runtime = has_installed_runtime();
    let cmd_args: &[&str] = match origin {
        Origin::ProductSet if check => &["set", "inspect"],
        Origin::ProductSet => &["set", "update"],
        Origin::OpenClisPackage if check && with_runtime => &["update", "--dry-run", "ox", "ox-runtime"],
        Origin::OpenClisPackage if check => &["update", "--dry-run", "ox"],
        Origin::OpenClisPackage if with_runtime => &["update", "ox", "ox-runtime"],
        Origin::OpenClisPackage => &["update", "ox"],
        Origin::LocalBuild(path) => {
            println!(
                "ox is running from a local build ({}). Rebuild from source or install via OpenCLIs.",
                path.display()
            );
            return 0;
        }
    };
    let manager = openclis_bin();
    match Command::new(&manager).args(cmd_args).status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(error) => {
            eprintln!("ox update: could not run {}: {error}", manager.display());
            1
        }
    }
}
