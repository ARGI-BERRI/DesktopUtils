use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[allow(dead_code)]
mod icon_art {
    include!("crates/wincommon/src/icon_art.rs");
}

pub fn embed_version_info(bin_name: &str, file_description: &str, app_icon: icon_art::AppIcon) {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../build_version.rs");
    println!("cargo:rerun-if-changed=../../crates/wincommon/src/icon_art.rs");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_DESCRIPTION");

    let pkg_ver = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.1.0".to_string());
    let mut parts = pkg_ver.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty());
    let major: u16 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor: u16 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch: u16 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let ver_comma = format!("{major},{minor},{patch},0");
    let ver_dot = format!("{major}.{minor}.{patch}.0");

    let comments = env::var("CARGO_PKG_DESCRIPTION")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| file_description.to_string())
        .replace('"', "'");

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR not set"));
    let ico_path = out_dir.join("app.ico");
    let rc_path = out_dir.join("version.rc");
    let res_path = out_dir.join("version.res");

    let ico_bytes = icon_art::encode_ico(
        icon_art::app_icon_glyph(app_icon),
        icon_art::IconSurface::AppExecutable,
        icon_art::EXE_ICON_SIZES,
    );
    fs::write(&ico_path, ico_bytes).expect("failed to write app.ico");

    let rc_content = format!(
        r#"1 ICON "app.ico"

1 VERSIONINFO
FILEVERSION {ver_comma}
PRODUCTVERSION {ver_comma}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "Comments", "{comments}"
            VALUE "CompanyName", "ARGIA"
            VALUE "FileDescription", "{file_description}"
            VALUE "FileVersion", "{ver_dot}"
            VALUE "InternalName", "{bin_name}"
            VALUE "LegalCopyright", "Copyright (c) 2026 ARGIA. Licensed under the Apache License, Version 2.0."
            VALUE "OriginalFilename", "{bin_name}.exe"
            VALUE "ProductName", "DesktopUtils"
            VALUE "ProductVersion", "{ver_dot}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
    );

    fs::write(&rc_path, rc_content).expect("failed to write version.rc");

    let rc_exe = find_rc_exe().expect("Windows SDK rc.exe not found");
    let output = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/i")
        .arg(&out_dir)
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .output()
        .unwrap_or_else(|e| panic!("failed to invoke {}: {e}", rc_exe.display()));

    if !output.status.success() {
        panic!(
            "rc.exe failed ({}):\nstdout: {}\nstderr: {}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    println!("cargo:rustc-link-arg-bin={bin_name}={}", res_path.display());
}

fn find_rc_exe() -> Option<PathBuf> {
    if let Ok(path_var) = env::var("PATH") {
        for dir in env::split_paths(&path_var) {
            let candidate = dir.join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let Ok(entries) = fs::read_dir(kits_bin) else {
        return None;
    };

    let mut versions: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|ent| ent.path()))
        .map(|p| p.join("x64").join("rc.exe"))
        .filter(|p| p.is_file())
        .collect();

    versions.sort();
    versions.pop()
}
