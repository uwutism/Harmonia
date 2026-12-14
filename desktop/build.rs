use std::path::{Path, PathBuf};
use std::process::Command;

fn find_windows_rc() -> Option<PathBuf> {
    if let Ok(rc_env) = std::env::var("RC") {
        let p = PathBuf::from(rc_env);
        if p.is_file() {
            return Some(p);
        }
    }
    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = std::fs::read_dir(kits_bin) {
        let mut versions: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path().join("x64").join("rc.exe"))
            .filter(|p| p.is_file())
            .collect();
        versions.sort();
        if let Some(latest) = versions.pop() {
            return Some(latest);
        }
    }
    None
}

fn main() {
    slint_build::compile("ui/app.slint").unwrap();

    println!("cargo:rerun-if-changed=assets/harmonia.ico");
    println!("cargo:rerun-if-changed=assets/harmonia.rc");
    println!("cargo:rerun-if-changed=ui/assets/harmonia_logo.png");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "windows" && target_env == "msvc" {
        let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
        let rc_file = manifest_dir.join("assets").join("harmonia.rc");
        let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
        let res_file = out_dir.join("harmonia_icon.res");

        if rc_file.is_file() {
            if let Some(rc_exe) = find_windows_rc() {
                let status = Command::new(&rc_exe)
                    .arg("/nologo")
                    .arg("/fo")
                    .arg(&res_file)
                    .arg(&rc_file)
                    .status();
                match status {
                    Ok(s) if s.success() && res_file.is_file() => {
                        println!(
                            "cargo:rustc-link-arg-bin=harmonia-desktop={}",
                            res_file.display()
                        );
                    }
                    Ok(s) => {
                        println!("cargo:warning=rc.exe failed with status {s}; exe icon skipped");
                    }
                    Err(e) => {
                        println!("cargo:warning=failed to run rc.exe ({e}); exe icon skipped");
                    }
                }
            }
        }
    }
}
