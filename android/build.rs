fn main() {
    println!("cargo::rustc-check-cfg=cfg(harmonia_ndk_hash_memory_shim)");

    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("android") && need_ndk_hash_memory_shim() {
        println!("cargo:rustc-cfg=harmonia_ndk_hash_memory_shim");
    }

    slint_build::compile("ui/mobile_app.slint").unwrap();
}

fn unescape_properties_path(raw: &str) -> PathBuf {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.trim().chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(&next) = chars.peek() {
                if matches!(next, '\\' | ':' | '=') {
                    out.push(next);
                    chars.next();
                    continue;
                }
            }
        }
        out.push(c);
    }
    PathBuf::from(out)
}

fn read_local_properties_entry(key: &str) -> Option<PathBuf> {
    let content = std::fs::read_to_string("local.properties").ok()?;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') || trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix(key) {
            if let Some(val) = rest.trim_start().strip_prefix('=') {
                let path = unescape_properties_path(val);
                if path.exists() {
                    return Some(path);
                }
            }
        }
    }
    None
}

fn discover_android_sdk_dir() -> Option<PathBuf> {
    for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Ok(val) = std::env::var(var) {
            let p = PathBuf::from(val);
            if p.exists() {
                return Some(p);
            }
        }
    }
    if let Some(p) = read_local_properties_entry("sdk.dir") {
        return Some(p);
    }
    #[cfg(target_os = "windows")]
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let p = PathBuf::from(local_app_data).join("Android").join("Sdk");
        if p.exists() {
            return Some(p);
        }
    }
    #[cfg(target_os = "macos")]
    if let Ok(home) = std::env::var("HOME") {
        let p = PathBuf::from(home)
            .join("Library")
            .join("Android")
            .join("sdk");
        if p.exists() {
            return Some(p);
        }
    }
    #[cfg(target_os = "linux")]
    if let Ok(home) = std::env::var("HOME") {
        let p = PathBuf::from(home).join("Android").join("Sdk");
        if p.exists() {
            return Some(p);
        }
    }
    None
}

fn discover_android_ndk_dir() -> Option<PathBuf> {
    for var in ["ANDROID_NDK_HOME", "ANDROID_NDK_ROOT", "ANDROID_NDK"] {
        if let Ok(val) = std::env::var(var) {
            let p = PathBuf::from(val);
            if p.join("source.properties").exists() {
                return Some(p);
            }
        }
    }
    if let Some(p) = read_local_properties_entry("ndk.dir") {
        if p.join("source.properties").exists() {
            return Some(p);
        }
    }
    if let Some(sdk) = discover_android_sdk_dir() {
        let ndk_parent = sdk.join("ndk");
        if let Ok(entries) = std::fs::read_dir(&ndk_parent) {
            let mut candidates: Vec<PathBuf> = entries
                .filter_map(|e| e.ok().map(|entry| entry.path()))
                .filter(|p| p.join("source.properties").exists())
                .collect();
            candidates.sort();
            if let Some(latest) = candidates.pop() {
                return Some(latest);
            }
        }
    }
    None
}

fn need_ndk_hash_memory_shim() -> bool {
    println!("cargo:rerun-if-env-changed=ANDROID_NDK_HOME");
    println!("cargo:rerun-if-env-changed=ANDROID_NDK_ROOT");
    println!("cargo:rerun-if-env-changed=ANDROID_HOME");
    println!("cargo:rerun-if-env-changed=ANDROID_SDK_ROOT");
    println!("cargo:rerun-if-changed=local.properties");
    let Some(dir) = discover_android_ndk_dir() else {
        return true;
    };
    let props = dir.join("source.properties");
    let Ok(contents) = std::fs::read_to_string(props) else {
        return true;
    };
    for line in contents.lines() {
        if let Some(ver) = line.strip_prefix("Pkg.Revision") {
            let trimmed = ver.trim_start_matches(|c: char| c == ' ' || c == '=');
            if let Some(major) = trimmed
                .split('.')
                .next()
                .and_then(|m| m.parse::<u32>().ok())
            {
                return major < 27;
            }
        }
    }
    true
}

use std::path::PathBuf;
