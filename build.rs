use std::path::Path;
use std::process::Command;

fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches('v');
    let core = trimmed.split('-').next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    Some((major, minor, patch))
}

fn resolve_effective_version() -> String {
    if let Ok(app_ver) = std::env::var("APP_VERSION") {
        let trimmed = app_ver.trim().trim_start_matches('v');
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }

    let pkg_ver = env!("CARGO_PKG_VERSION").trim().trim_start_matches('v');
    let pkg_semver = parse_semver(pkg_ver);

    let git_tag = Command::new("git")
        .args(["describe", "--tags", "--abbrev=0"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|s| s.trim().trim_start_matches('v').to_string());

    if let (Some(tag), Some(pkg_s)) = (git_tag, pkg_semver) {
        if let Some(tag_s) = parse_semver(&tag) {
            if tag_s > pkg_s {
                return tag;
            }
        }
    }

    pkg_ver.to_string()
}

fn main() {
    println!("cargo:rerun-if-env-changed=APP_VERSION");
    for git_path in [".git/HEAD", ".git/packed-refs", ".git/refs/tags"] {
        if Path::new(git_path).exists() {
            println!("cargo:rerun-if-changed={git_path}");
        }
    }

    let effective_version = resolve_effective_version();
    println!("cargo:rustc-env=EFFECTIVE_APP_VERSION={effective_version}");

    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/app.slint", config)
        .expect("Slint UI konnte nicht kompiliert werden");

    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("images/app_icon.ico");
        res.set("FileVersion", &effective_version);
        res.set("ProductVersion", &effective_version);
        if let Some((maj, min, pat)) = parse_semver(&effective_version) {
            let packed = (maj << 48) | (min << 32) | (pat << 16);
            res.set_version_info(winresource::VersionInfo::FILEVERSION, packed);
            res.set_version_info(winresource::VersionInfo::PRODUCTVERSION, packed);
        }
        res.compile()
            .expect("Windows-Icon-Ressource konnte nicht kompiliert werden");
    }
}
