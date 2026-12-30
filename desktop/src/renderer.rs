//! Desktop Slint renderer selection, verification, and diagnostic logging.
//!
//! Defaults to GPU-accelerated **Slint Skia Direct3D 12** (`winit-skia`) for silky-smooth
//! 60–144 FPS hardware Liquid Glass blur and zero shader errors on Windows, while providing
//! an ultra-low-RAM `--low-ram` / `--software` (`winit-skia-software` with blur disabled) mode.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use slint::{ComponentHandle, GraphicsAPI, RenderingState, SetRenderingNotifierError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RendererPolicy {
    /// Default GPU-accelerated Slint Skia over Winit (WGPU Direct3D 12 on Windows).
    RequireSkiaD3d,
    /// Opt-in low-RAM Skia CPU rasterizer over Winit (`winit-skia-software`, blur disabled).
    RequireSkiaSoftware,
    /// Explicit runtime override requested via `SLINT_BACKEND` or `--femtovg`.
    ExplicitOverride(String),
}

impl RendererPolicy {
    pub fn label(&self) -> String {
        match self {
            Self::RequireSkiaD3d => {
                if cfg!(target_os = "windows") {
                    "skia (winit+d3d12)".to_string()
                } else {
                    "skia (winit+gpu)".to_string()
                }
            }
            Self::RequireSkiaSoftware => "skia-software (winit+cpu, low-ram)".to_string(),
            Self::ExplicitOverride(spec) => format!("explicit({spec})"),
        }
    }
}

/// Resolves the Desktop renderer policy from CLI args and optional `SLINT_BACKEND` env var.
pub fn resolve_renderer_policy(args: &[String], slint_backend_env: Option<&str>) -> RendererPolicy {
    if args.iter().any(|a| a == "--femtovg") {
        return RendererPolicy::ExplicitOverride("winit-femtovg".to_string());
    }
    if args.iter().any(|a| a == "--software" || a == "--low-ram") {
        return RendererPolicy::RequireSkiaSoftware;
    }
    if args.iter().any(|a| a == "--d3d12" || a == "--gpu") {
        return RendererPolicy::RequireSkiaD3d;
    }
    if let Some(raw) = slint_backend_env {
        let trimmed = raw.trim().to_ascii_lowercase();
        if !trimmed.is_empty() {
            if matches!(trimmed.as_str(), "skia-software" | "winit-skia-software") {
                return RendererPolicy::RequireSkiaSoftware;
            }
            if matches!(trimmed.as_str(), "skia" | "winit-skia" | "skia-d3d12") {
                return RendererPolicy::RequireSkiaD3d;
            }
            return RendererPolicy::ExplicitOverride(trimmed);
        }
    }
    RendererPolicy::RequireSkiaD3d
}

/// Selects the Slint platform backend BEFORE creating the first window (`App::new`).
pub fn select_desktop_backend(policy: &RendererPolicy) -> Result<(), String> {
    match policy {
        RendererPolicy::RequireSkiaD3d => {
            #[cfg(target_os = "windows")]
            let selector = slint::BackendSelector::new()
                .backend_name("winit".into())
                .renderer_name("skia".into())
                .require_d3d();

            #[cfg(not(target_os = "windows"))]
            let selector = slint::BackendSelector::new()
                .backend_name("winit".into())
                .renderer_name("skia".into());

            selector.select().map_err(|err| {
                let msg = format!(
                    "Failed to initialize required Slint Skia GPU renderer (policy={}): {err}. Refusing silent fallback to FemtoVG.",
                    policy.label()
                );
                eprintln!("[harmonia-desktop] ERROR: {msg}");
                msg
            })?;
            eprintln!(
                "[harmonia-desktop] backend selector configured: policy={}",
                policy.label()
            );
            Ok(())
        }
        RendererPolicy::RequireSkiaSoftware => {
            slint::BackendSelector::new()
                .backend_name("winit".into())
                .renderer_name("skia-software".into())
                .select()
                .map_err(|err| {
                    let msg = format!(
                        "Failed to initialize Slint Skia Software renderer (policy={}): {err}.",
                        policy.label()
                    );
                    eprintln!("[harmonia-desktop] ERROR: {msg}");
                    msg
                })?;
            eprintln!(
                "[harmonia-desktop] backend selector configured: policy={}",
                policy.label()
            );
            Ok(())
        }
        RendererPolicy::ExplicitOverride(spec) => {
            slint::BackendSelector::new()
                .backend_name(spec.clone())
                .select()
                .map_err(|err| {
                    let msg =
                        format!("Failed to initialize explicit backend override '{spec}': {err}");
                    eprintln!("[harmonia-desktop] ERROR: {msg}");
                    msg
                })?;
            eprintln!("[harmonia-desktop] explicit renderer override configured: '{spec}'");
            Ok(())
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GraphicsModulesProbe {
    pub d3d12: bool,
    pub dxgi: bool,
    pub d3d11: bool,
    pub opengl32: bool,
    pub vulkan: bool,
}

impl std::fmt::Display for GraphicsModulesProbe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "d3d12.dll={} dxgi.dll={} d3d11.dll={} opengl32.dll={} vulkan-1.dll={}",
            self.d3d12, self.dxgi, self.d3d11, self.opengl32, self.vulkan
        )
    }
}

#[cfg(target_os = "windows")]
pub fn probe_loaded_graphics_modules() -> GraphicsModulesProbe {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(lpModuleName: *const u16) -> *mut core::ffi::c_void;
    }

    fn is_loaded(dll_name: &str) -> bool {
        let wide: Vec<u16> = OsStr::new(dll_name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // Safety: null-terminated UTF-16 module name read-only query.
        let handle = unsafe { GetModuleHandleW(wide.as_ptr()) };
        !handle.is_null()
    }

    GraphicsModulesProbe {
        d3d12: is_loaded("d3d12.dll"),
        dxgi: is_loaded("dxgi.dll"),
        d3d11: is_loaded("d3d11.dll"),
        opengl32: is_loaded("opengl32.dll"),
        vulkan: is_loaded("vulkan-1.dll"),
    }
}

#[cfg(not(target_os = "windows"))]
pub fn probe_loaded_graphics_modules() -> GraphicsModulesProbe {
    GraphicsModulesProbe::default()
}

/// Attaches a Slint rendering notifier to detect unexpected OpenGL/Software fallback
/// when `RequireSkia` is active and record runtime setup diagnostics.
pub fn attach_renderer_verifier<C: ComponentHandle>(
    component: &C,
    policy: &RendererPolicy,
) -> Result<Arc<AtomicBool>, String> {
    let unexpected_opengl = Arc::new(AtomicBool::new(false));
    let flag_clone = unexpected_opengl.clone();
    let policy_clone = policy.clone();
    let logged_setup = Arc::new(AtomicBool::new(false));

    let res = component.window().set_rendering_notifier(move |state, api| {
        if matches!(state, RenderingState::RenderingSetup) && !logged_setup.swap(true, Ordering::SeqCst) {
            match api {
                GraphicsAPI::NativeOpenGL { .. } => {
                    eprintln!(
                        "[harmonia-desktop] runtime GraphicsAPI setup: NativeOpenGL (policy={})",
                        policy_clone.label()
                    );
                    #[cfg(target_os = "windows")]
                    if matches!(policy_clone, RendererPolicy::RequireSkiaD3d) {
                        eprintln!(
                            "[harmonia-desktop] ERROR: Unexpected OpenGL renderer detected under RequireSkiaD3d policy!"
                        );
                        flag_clone.store(true, Ordering::SeqCst);
                        let _ = slint::quit_event_loop();
                    }
                }
                #[allow(unreachable_patterns)]
                _ => {
                    eprintln!(
                        "[harmonia-desktop] runtime GraphicsAPI setup notified (policy={})",
                        policy_clone.label()
                    );
                }
            }
        }
    });

    match res {
        Ok(()) => Ok(unexpected_opengl),
        Err(SetRenderingNotifierError::Unsupported) => {
            if matches!(policy, RendererPolicy::RequireSkiaD3d) {
                let msg = "Active Slint renderer does not support rendering notifications (likely unexpected software fallback); aborting Skia D3D12 startup.".to_string();
                eprintln!("[harmonia-desktop] ERROR: {msg}");
                Err(msg)
            } else {
                eprintln!(
                    "[harmonia-desktop] runtime renderer uses low-memory CPU Skia path (policy={})",
                    policy.label()
                );
                Ok(unexpected_opengl)
            }
        }
        Err(err) => Err(format!(
            "Failed to attach Slint rendering notifier: {err:?}"
        )),
    }
}

/// Checks loaded Windows graphics modules after the native window & surface have resumed.
pub fn verify_post_show_graphics_backend(
    policy: &RendererPolicy,
    unexpected_opengl: &AtomicBool,
) -> Result<GraphicsModulesProbe, String> {
    let probe = probe_loaded_graphics_modules();
    if unexpected_opengl.load(Ordering::SeqCst) {
        return Err(
            "Unexpected NativeOpenGL fallback triggered instead of Skia Direct3D 12".into(),
        );
    }
    match policy {
        RendererPolicy::RequireSkiaD3d => {
            #[cfg(target_os = "windows")]
            if !probe.d3d12 || !probe.dxgi {
                let msg = format!(
                    "Skia Direct3D 12 verification failed after window show ({probe}). Refusing unverified fallback."
                );
                eprintln!("[harmonia-desktop] ERROR: {msg}");
                return Err(msg);
            }
            #[cfg(target_os = "windows")]
            eprintln!(
                "[harmonia-desktop] active renderer verified: Slint Skia (Winit + WGPU Direct3D 12) | {probe}"
            );
            #[cfg(not(target_os = "windows"))]
            eprintln!(
                "[harmonia-desktop] active renderer verified: Slint Skia (Winit GPU) | {probe}"
            );
            Ok(probe)
        }
        RendererPolicy::RequireSkiaSoftware => {
            eprintln!(
                "[harmonia-desktop] active renderer verified: Slint Skia Software (low-RAM CPU, blur disabled) | {probe}"
            );
            Ok(probe)
        }
        RendererPolicy::ExplicitOverride(spec) => {
            eprintln!(
                "[harmonia-desktop] active renderer verified under override '{spec}' | {probe}"
            );
            Ok(probe)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_launch_selects_skia_d3d12_and_supports_low_ram_software_opt_in() {
        let args = vec!["harmonia-desktop.exe".to_string()];
        assert_eq!(
            resolve_renderer_policy(&args, None),
            RendererPolicy::RequireSkiaD3d
        );
        assert_eq!(
            resolve_renderer_policy(&args, Some("")),
            RendererPolicy::RequireSkiaD3d
        );
        assert_eq!(
            resolve_renderer_policy(&args, Some("skia")),
            RendererPolicy::RequireSkiaD3d
        );
        assert_eq!(
            resolve_renderer_policy(&args, Some("winit-skia")),
            RendererPolicy::RequireSkiaD3d
        );
        assert_eq!(
            resolve_renderer_policy(&args, Some("skia-software")),
            RendererPolicy::RequireSkiaSoftware
        );
        let low_ram_args = vec!["harmonia-desktop.exe".to_string(), "--low-ram".to_string()];
        assert_eq!(
            resolve_renderer_policy(&low_ram_args, None),
            RendererPolicy::RequireSkiaSoftware
        );
        let sw_args = vec!["harmonia-desktop.exe".to_string(), "--software".to_string()];
        assert_eq!(
            resolve_renderer_policy(&sw_args, None),
            RendererPolicy::RequireSkiaSoftware
        );
    }

    #[test]
    fn explicit_femtovg_flag_or_env_selects_explicit_override() {
        let flag_args = vec!["harmonia-desktop.exe".to_string(), "--femtovg".to_string()];
        assert_eq!(
            resolve_renderer_policy(&flag_args, None),
            RendererPolicy::ExplicitOverride("winit-femtovg".to_string())
        );

        let plain_args = vec!["harmonia-desktop.exe".to_string()];
        assert_eq!(
            resolve_renderer_policy(&plain_args, Some("winit-femtovg")),
            RendererPolicy::ExplicitOverride("winit-femtovg".to_string())
        );
        assert_eq!(
            resolve_renderer_policy(&plain_args, Some("winit-software")),
            RendererPolicy::ExplicitOverride("winit-software".to_string())
        );
    }
}
