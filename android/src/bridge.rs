//! Platform bridge between Rust core and Android Kotlin services
//! (`KeystoreSecureStorage`, `HarmoniaAudioService`, `QrScannerActivity`, `HarmoniaActivity`).

#[derive(Debug, Clone, Copy, Default)]
pub struct SafeAreaInsets {
    pub top: f32,
    pub bottom: f32,
    pub left: f32,
    pub right: f32,
    pub ime_bottom: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemAppearance {
    pub is_dark: bool,
    pub reduced_motion: bool,
}

impl Default for SystemAppearance {
    fn default() -> Self {
        Self {
            is_dark: true,
            reduced_motion: false,
        }
    }
}

/// Events emitted by the embedded `QrScannerActivity` or `harmonia://pair` deep links.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QrEvent {
    Scanned { raw: String, from_deep_link: bool },
    Cancelled,
    Error(String),
}

/// Events emitted by Android's document/gallery picker for playlist covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImagePickEvent {
    Picked(String),
    Cancelled,
    Error(String),
}

/// Events emitted by Android's SAF folder picker and music scanner (`SafMusicScanner`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SafScanEvent {
    Complete {
        tree_uri: String,
        folder_name: String,
        tracks_json: String,
    },
    Error(String),
    Cancelled,
}

const MAX_PENDING_HUB_EVENTS: usize = 16;

struct EventHub<T> {
    callback: Option<Box<dyn FnMut(T) + Send>>,
    pending: Vec<T>,
}

impl<T> EventHub<T> {
    const fn new() -> Self {
        Self {
            callback: None,
            pending: Vec::new(),
        }
    }

    fn set_callback(&mut self, mut cb: Box<dyn FnMut(T) + Send>) {
        for ev in self.pending.drain(..) {
            cb(ev);
        }
        self.callback = Some(cb);
    }

    fn dispatch(&mut self, event: T) {
        if let Some(cb) = self.callback.as_mut() {
            cb(event);
        } else {
            if self.pending.len() >= MAX_PENDING_HUB_EVENTS {
                self.pending.remove(0);
            }
            self.pending.push(event);
        }
    }
}

static QR_EVENT_HUB: std::sync::Mutex<EventHub<QrEvent>> = std::sync::Mutex::new(EventHub::new());
static IMAGE_PICK_EVENT_HUB: std::sync::Mutex<EventHub<ImagePickEvent>> =
    std::sync::Mutex::new(EventHub::new());
static SAF_SCAN_EVENT_HUB: std::sync::Mutex<EventHub<SafScanEvent>> =
    std::sync::Mutex::new(EventHub::new());

/// Register the Rust-side QR and deep-link handler, flushing any cold-start buffered events.
pub fn set_qr_event_callback(cb: Box<dyn FnMut(QrEvent) + Send>) {
    QR_EVENT_HUB.lock().unwrap().set_callback(cb);
}

/// Deliver a scanned QR payload, deep link, cancellation, or scanner error into Rust.
pub fn dispatch_qr_event(event: QrEvent) {
    QR_EVENT_HUB.lock().unwrap().dispatch(event);
}

/// Register the Rust-side image picker handler, flushing any buffered events.
pub fn set_image_pick_callback(cb: Box<dyn FnMut(ImagePickEvent) + Send>) {
    IMAGE_PICK_EVENT_HUB.lock().unwrap().set_callback(cb);
}

/// Deliver an image picker file path, cancellation, or error into Rust.
pub fn dispatch_image_pick_event(event: ImagePickEvent) {
    IMAGE_PICK_EVENT_HUB.lock().unwrap().dispatch(event);
}

/// Register the Rust-side SAF folder scan handler, flushing any buffered events.
pub fn set_saf_scan_callback(cb: Box<dyn FnMut(SafScanEvent) + Send>) {
    SAF_SCAN_EVENT_HUB.lock().unwrap().set_callback(cb);
}

/// Deliver a SAF folder scan completion, error, or cancellation into Rust.
pub fn dispatch_saf_scan_event(event: SafScanEvent) {
    SAF_SCAN_EVENT_HUB.lock().unwrap().dispatch(event);
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize)]
pub struct AndroidTailscaleStatus {
    #[serde(default)]
    pub installed: bool,
    #[serde(default)]
    pub vpn_active: bool,
    #[serde(default)]
    pub tailscale_ip: Option<String>,
    #[serde(default)]
    pub active_network: String,
}

pub fn parse_tailscale_status_json(raw: &str) -> AndroidTailscaleStatus {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return AndroidTailscaleStatus::default();
    }
    serde_json::from_str::<AndroidTailscaleStatus>(trimmed)
        .map(|mut status| {
            status.tailscale_ip = status
                .tailscale_ip
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            status.active_network = status.active_network.trim().to_string();
            status
        })
        .unwrap_or_default()
}

#[cfg(not(feature = "lite"))]
static TAILSCALE_STATUS_HUB: std::sync::LazyLock<
    std::sync::Mutex<EventHub<AndroidTailscaleStatus>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(EventHub::new()));

#[cfg(not(feature = "lite"))]
pub fn dispatch_tailscale_status(status: AndroidTailscaleStatus) {
    TAILSCALE_STATUS_HUB.lock().unwrap().dispatch(status);
}

#[cfg(not(feature = "lite"))]
static NETWORK_EVENT_HUB: std::sync::LazyLock<std::sync::Mutex<EventHub<String>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(EventHub::new()));

#[cfg(not(feature = "lite"))]
pub fn set_network_changed_callback(cb: Box<dyn FnMut(String) + Send>) {
    NETWORK_EVENT_HUB.lock().unwrap().set_callback(cb);
}

#[cfg(not(feature = "lite"))]
pub fn dispatch_network_changed(kind: String) {
    NETWORK_EVENT_HUB.lock().unwrap().dispatch(kind);
}

#[cfg(not(feature = "lite"))]
static STREAM_INFO_HUB: std::sync::LazyLock<std::sync::Mutex<EventHub<(String, String, String)>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(EventHub::new()));

#[cfg(not(feature = "lite"))]
pub fn set_stream_info_callback(cb: Box<dyn FnMut((String, String, String)) + Send>) {
    STREAM_INFO_HUB.lock().unwrap().set_callback(cb);
}

#[cfg(not(feature = "lite"))]
pub fn dispatch_stream_info(track_id: String, quality: String, format: String) {
    STREAM_INFO_HUB
        .lock()
        .unwrap()
        .dispatch((track_id, quality, format));
}

pub fn normalize_font_scale(raw: f32) -> f32 {
    if raw.is_finite() && raw > 0.0 {
        raw.clamp(0.85, 1.5)
    } else {
        1.0
    }
}

#[cfg(target_os = "android")]
mod imp {
    use super::SafeAreaInsets;
    use crate::storage::{StorageError, StoredCredentials};
    use jni::errors::Error as JniError;
    #[cfg(not(feature = "lite"))]
    use jni::objects::JByteArray;
    use jni::objects::{Global, JClass, JClassLoader, JObject, JString, JValue};
    use jni::refs::LoaderContext;
    use jni::strings::JNIStr;
    use jni::{jni_sig, jni_str, Env, EnvUnowned, JavaVM, Outcome};
    use std::mem::ManuallyDrop;
    use std::sync::{Mutex, OnceLock};
    use zeroize::Zeroizing;

    static LAST_INSETS: Mutex<SafeAreaInsets> = Mutex::new(SafeAreaInsets {
        top: 28.0,
        bottom: 18.0,
        left: 0.0,
        right: 0.0,
        ime_bottom: 0.0,
    });
    static APP_CONTEXT: OnceLock<Mutex<Option<(JavaVM, Global<JObject<'static>>)>>> =
        OnceLock::new();
    static APP_CLASS_LOADER: OnceLock<Mutex<Option<Global<JClassLoader<'static>>>>> =
        OnceLock::new();
    static APP_CLASS_LOADER_ERROR: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    static AUDIO_EVENT_CALLBACK: OnceLock<Mutex<Option<Box<dyn FnMut(String, i64) + Send>>>> =
        OnceLock::new();
    static INSETS_CALLBACK: OnceLock<Mutex<Option<Box<dyn FnMut(SafeAreaInsets) + Send>>>> =
        OnceLock::new();
    static LAST_FONT_SCALE: Mutex<f32> = Mutex::new(1.0);
    static FONT_SCALE_CALLBACK: OnceLock<Mutex<Option<Box<dyn FnMut(f32) + Send>>>> =
        OnceLock::new();
    static LAST_SYSTEM_APPEARANCE: Mutex<super::SystemAppearance> =
        Mutex::new(super::SystemAppearance {
            is_dark: true,
            reduced_motion: false,
        });
    static SYSTEM_APPEARANCE_CALLBACK: OnceLock<
        Mutex<Option<Box<dyn FnMut(super::SystemAppearance) + Send>>>,
    > = OnceLock::new();
    static LIFECYCLE_CALLBACK: OnceLock<Mutex<Option<Box<dyn FnMut(bool) + Send>>>> =
        OnceLock::new();

    fn with_android_context<F, R>(f: F) -> Result<R, String>
    where
        F: FnOnce(&mut Env<'_>, &JObject<'_>) -> Result<R, JniError>,
    {
        // Prefer long-lived ApplicationContext GlobalRef so foreground service / Keystore calls
        // remain valid even when NativeActivity is backgrounded or destroyed.
        if let Some(lock) = APP_CONTEXT.get() {
            let guard = lock.lock().unwrap();
            if let Some((ref vm, ref global_ctx)) = *guard {
                return vm
                    .attach_current_thread(|env| -> Result<R, JniError> {
                        f(env, global_ctx.as_ref())
                    })
                    .map_err(|e| e.to_string());
            }
        }

        let ctx = ndk_context::android_context();
        let vm_ptr = ctx.vm();
        let activity_ptr = ctx.context();
        if vm_ptr.is_null() || activity_ptr.is_null() {
            return Err("Android context not initialized".into());
        }
        let vm = unsafe { JavaVM::from_raw(vm_ptr.cast()) };
        vm.attach_current_thread(|env| -> Result<R, JniError> {
            let ctx_obj = ManuallyDrop::new(unsafe { JObject::from_raw(env, activity_ptr.cast()) });
            f(env, &ctx_obj)
        })
        .map_err(|e| e.to_string())
    }

    fn load_app_class<'local>(
        env: &mut Env<'local>,
        ctx: &JObject<'_>,
        binary_name: &JNIStr,
    ) -> Result<JClass<'local>, JniError> {
        let cached_loader: Option<JClassLoader<'local>> = {
            let lock = APP_CLASS_LOADER.get_or_init(|| Mutex::new(None));
            let guard = lock.lock().unwrap();
            match guard.as_ref() {
                Some(global_loader) => {
                    let loader_ref: &JClassLoader<'static> = global_loader;
                    let local = env.new_local_ref(loader_ref)?;
                    if local.is_null() {
                        None
                    } else {
                        Some(local)
                    }
                }
                None => None,
            }
        };

        if let Some(loader) = cached_loader {
            return LoaderContext::Loader(&loader).load_class(env, binary_name, true);
        }

        // Fallback for early calls before HarmoniaBridge.nativeInitAppContext caches the loader:
        // query Context#getClassLoader() (unlike ctx.getClass().getClassLoader(), which resolves
        // BootClassLoader for android.app.Application).
        if !ctx.is_null() {
            let loader_obj = env
                .call_method(
                    ctx,
                    jni_str!("getClassLoader"),
                    jni_sig!(() -> java.lang.ClassLoader),
                    &[],
                )
                .or_else(|err| {
                    if env.exception_check() {
                        env.exception_catch()?;
                    }
                    Err(err)
                })?
                .l()?;
            if !loader_obj.is_null() {
                let loader = env.cast_local::<JClassLoader>(loader_obj)?;
                return LoaderContext::Loader(&loader).load_class(env, binary_name, true);
            }
        }

        if let Some(err_lock) = APP_CLASS_LOADER_ERROR.get() {
            if let Some(ref init_err) = *err_lock.lock().unwrap() {
                eprintln!("{init_err}");
            }
        }

        if ctx.is_null() {
            Err(JniError::NullPtr(
                "Application context is null and app ClassLoader is not cached",
            ))
        } else {
            Err(JniError::NullPtr(
                "Context.getClassLoader() returned null and app ClassLoader is not cached",
            ))
        }
    }

    fn keystore_load_string(method: &JNIStr) -> Result<Option<String>, StorageError> {
        with_android_context(|env, ctx| {
            let cls = load_app_class(
                env,
                ctx,
                jni_str!("dev.harmonia.android.KeystoreSecureStorage"),
            )?;
            let res = env.call_static_method(
                &cls,
                method,
                jni_sig!((android.content.Context) -> java.lang.String),
                &[JValue::Object(ctx)],
            )?;
            let j_obj = res.l()?;
            if j_obj.is_null() {
                return Ok(None);
            }
            let j_str = env.cast_local::<JString>(j_obj)?;
            let chars = j_str.mutf8_chars(env)?;
            let text = chars.to_str().to_string();
            if text.trim().is_empty() {
                Ok(None)
            } else {
                Ok(Some(text))
            }
        })
        .map_err(StorageError::Unavailable)
    }

    fn keystore_save_string(method: &JNIStr, value: &str) -> Result<(), StorageError> {
        with_android_context(|env, ctx| {
            let cls = load_app_class(
                env,
                ctx,
                jni_str!("dev.harmonia.android.KeystoreSecureStorage"),
            )?;
            let j_val = env.new_string(value)?;
            env.call_static_method(
                &cls,
                method,
                jni_sig!((android.content.Context, java.lang.String) -> void),
                &[JValue::Object(ctx), JValue::Object(j_val.as_ref())],
            )?;
            Ok(())
        })
        .map_err(StorageError::Unavailable)
    }

    fn keystore_clear_key(method: &JNIStr) -> Result<(), StorageError> {
        with_android_context(|env, ctx| {
            let cls = load_app_class(
                env,
                ctx,
                jni_str!("dev.harmonia.android.KeystoreSecureStorage"),
            )?;
            env.call_static_method(
                &cls,
                method,
                jni_sig!((android.content.Context) -> void),
                &[JValue::Object(ctx)],
            )?;
            Ok(())
        })
        .map_err(StorageError::Unavailable)
    }

    pub fn keystore_load_credentials() -> Result<Option<StoredCredentials>, StorageError> {
        let Some(raw) = keystore_load_string(jni_str!("loadCredentialsJson"))? else {
            return Ok(None);
        };
        let creds: StoredCredentials =
            serde_json::from_str(&raw).map_err(|e| StorageError::Unavailable(e.to_string()))?;
        Ok(Some(creds))
    }

    pub fn keystore_save_credentials(creds: &StoredCredentials) -> Result<(), StorageError> {
        let json = serde_json::to_string(creds).map_err(|e| StorageError::Io(e.to_string()))?;
        keystore_save_string(jni_str!("saveCredentialsJson"), &json)
    }

    pub fn keystore_clear_credentials() -> Result<(), StorageError> {
        keystore_clear_key(jni_str!("clearCredentials"))
    }

    pub fn keystore_save_pending(json: &[u8]) -> Result<(), StorageError> {
        let text = std::str::from_utf8(json).map_err(|_| StorageError::Corrupted)?;
        keystore_save_string(jni_str!("savePendingPairing"), text)
    }

    pub fn keystore_load_pending() -> Result<Option<Zeroizing<Vec<u8>>>, StorageError> {
        let Some(text) = keystore_load_string(jni_str!("loadPendingPairing"))? else {
            return Ok(None);
        };
        Ok(Some(Zeroizing::new(text.into_bytes())))
    }

    pub fn keystore_clear_pending() -> Result<(), StorageError> {
        keystore_clear_key(jni_str!("clearPendingPairing"))
    }

    fn call_bridge_void(method: &JNIStr) {
        let _ = with_android_context(|env, ctx| {
            let cls = load_app_class(env, ctx, jni_str!("dev.harmonia.android.HarmoniaBridge"))?;
            env.call_static_method(
                &cls,
                method,
                jni_sig!((android.content.Context) -> void),
                &[JValue::Object(ctx)],
            )?;
            Ok(())
        });
    }

    pub fn launch_qr_scanner() {
        call_bridge_void(jni_str!("launchQrScanner"));
    }

    pub fn launch_image_picker() {
        call_bridge_void(jni_str!("launchImagePicker"));
    }

    pub fn launch_saf_folder_picker() {
        call_bridge_void(jni_str!("launchSafFolderPicker"));
    }

    pub fn rescan_saf_folder() {
        call_bridge_void(jni_str!("rescanSafFolder"));
    }

    pub fn restore_saf_folder() {
        call_bridge_void(jni_str!("restoreSafFolder"));
    }

    pub fn query_tailscale_status() -> super::AndroidTailscaleStatus {
        let res = with_android_context(|env, ctx| {
            let cls = load_app_class(env, ctx, jni_str!("dev.harmonia.android.HarmoniaBridge"))?;
            let val = env.call_static_method(
                &cls,
                jni_str!("getTailscaleStatusJson"),
                jni_sig!((android.content.Context) -> java.lang.String),
                &[JValue::Object(ctx)],
            )?;
            let obj = val.l()?;
            if obj.is_null() {
                return Ok(String::new());
            }
            let j_str = env.cast_local::<JString>(obj)?;
            let text = j_str.mutf8_chars(env)?.to_str().to_string();
            Ok(text)
        });
        match res {
            Ok(raw) => super::parse_tailscale_status_json(&raw),
            Err(_) => super::AndroidTailscaleStatus::default(),
        }
    }

    pub fn open_or_connect_tailscale() -> bool {
        with_android_context(|env, ctx| {
            let cls = load_app_class(env, ctx, jni_str!("dev.harmonia.android.HarmoniaBridge"))?;
            let val = env.call_static_method(
                &cls,
                jni_str!("openOrConnectTailscale"),
                jni_sig!((android.content.Context) -> boolean),
                &[JValue::Object(ctx)],
            )?;
            val.z()
        })
        .unwrap_or(false)
    }

    #[cfg(not(feature = "lite"))]
    pub fn set_tailscale_status_callback(cb: Box<dyn FnMut(super::AndroidTailscaleStatus) + Send>) {
        super::TAILSCALE_STATUS_HUB.lock().unwrap().set_callback(cb);
    }

    #[cfg(feature = "lite")]
    pub fn set_tailscale_status_callback(
        _cb: Box<dyn FnMut(super::AndroidTailscaleStatus) + Send>,
    ) {
    }

    #[allow(clippy::too_many_arguments)]
    pub fn audio_play(
        stream_url: &str,
        token: &str,
        track_id: &str,
        title: &str,
        artist: &str,
        album: &str,
        artwork_url: &str,
        duration_ms: i64,
        volume: f32,
    ) {
        let _ = with_android_context(|env, ctx| {
            let cls = load_app_class(env, ctx, jni_str!("dev.harmonia.android.HarmoniaBridge"))?;
            let j_url = env.new_string(stream_url)?;
            let j_tok = env.new_string(token)?;
            let j_tid = env.new_string(track_id)?;
            let j_title = env.new_string(title)?;
            let j_artist = env.new_string(artist)?;
            let j_album = env.new_string(album)?;
            let j_art = env.new_string(artwork_url)?;
            env.call_static_method(
                &cls,
                jni_str!("playStream"),
                jni_sig!((
                    android.content.Context,
                    java.lang.String,
                    java.lang.String,
                    java.lang.String,
                    java.lang.String,
                    java.lang.String,
                    java.lang.String,
                    java.lang.String,
                    long,
                    float
                ) -> void),
                &[
                    JValue::Object(ctx),
                    JValue::Object(j_url.as_ref()),
                    JValue::Object(j_tok.as_ref()),
                    JValue::Object(j_tid.as_ref()),
                    JValue::Object(j_title.as_ref()),
                    JValue::Object(j_artist.as_ref()),
                    JValue::Object(j_album.as_ref()),
                    JValue::Object(j_art.as_ref()),
                    JValue::Long(duration_ms),
                    JValue::Float(volume),
                ],
            )?;
            Ok(())
        });
    }

    pub fn audio_pause() {
        call_bridge_void(jni_str!("pause"));
    }

    pub fn audio_resume() {
        call_bridge_void(jni_str!("resume"));
    }

    pub fn audio_stop() {
        call_bridge_void(jni_str!("stop"));
    }

    pub fn audio_seek_ms(position_ms: i64) {
        let _ = with_android_context(|env, ctx| {
            let cls = load_app_class(env, ctx, jni_str!("dev.harmonia.android.HarmoniaBridge"))?;
            env.call_static_method(
                &cls,
                jni_str!("seekTo"),
                jni_sig!((android.content.Context, long) -> void),
                &[JValue::Object(ctx), JValue::Long(position_ms)],
            )?;
            Ok(())
        });
    }

    pub fn audio_set_volume(volume: f32) {
        let _ = with_android_context(|env, ctx| {
            let cls = load_app_class(env, ctx, jni_str!("dev.harmonia.android.HarmoniaBridge"))?;
            env.call_static_method(
                &cls,
                jni_str!("setVolume"),
                jni_sig!((android.content.Context, float) -> void),
                &[JValue::Object(ctx), JValue::Float(volume)],
            )?;
            Ok(())
        });
    }

    pub fn audio_switch_quality(stream_url: &str, token: &str, track_id: &str, position_ms: i64) {
        let _ = with_android_context(|env, ctx| {
            let cls = load_app_class(env, ctx, jni_str!("dev.harmonia.android.HarmoniaBridge"))?;
            let j_url = env.new_string(stream_url)?;
            let j_tok = env.new_string(token)?;
            let j_tid = env.new_string(track_id)?;
            env.call_static_method(
                &cls,
                jni_str!("switchStreamQuality"),
                jni_sig!((android.content.Context, java.lang.String, java.lang.String, java.lang.String, long) -> void),
                &[
                    JValue::Object(ctx),
                    JValue::Object(j_url.as_ref()),
                    JValue::Object(j_tok.as_ref()),
                    JValue::Object(j_tid.as_ref()),
                    JValue::Long(position_ms),
                ],
            )?;
            Ok(())
        });
    }

    pub fn current_safe_insets() -> SafeAreaInsets {
        *LAST_INSETS.lock().unwrap()
    }

    pub fn current_font_scale() -> f32 {
        *LAST_FONT_SCALE.lock().unwrap()
    }

    pub fn current_system_appearance() -> super::SystemAppearance {
        *LAST_SYSTEM_APPEARANCE.lock().unwrap()
    }

    pub fn notify_system_bar_appearance(is_light: bool) {
        let _ = with_android_context(|env, ctx| {
            let cls = load_app_class(env, ctx, jni_str!("dev.harmonia.android.HarmoniaBridge"))?;
            env.call_static_method(
                &cls,
                jni_str!("setSystemBarAppearance"),
                jni_sig!((boolean) -> void),
                &[JValue::Bool(is_light)],
            )?;
            Ok(())
        });
    }

    pub fn set_audio_event_callback(cb: Box<dyn FnMut(String, i64) + Send>) {
        let lock = AUDIO_EVENT_CALLBACK.get_or_init(|| Mutex::new(None));
        *lock.lock().unwrap() = Some(cb);
    }

    pub fn set_insets_callback(cb: Box<dyn FnMut(SafeAreaInsets) + Send>) {
        let lock = INSETS_CALLBACK.get_or_init(|| Mutex::new(None));
        *lock.lock().unwrap() = Some(cb);
    }

    pub fn set_font_scale_callback(cb: Box<dyn FnMut(f32) + Send>) {
        let lock = FONT_SCALE_CALLBACK.get_or_init(|| Mutex::new(None));
        *lock.lock().unwrap() = Some(cb);
    }

    pub fn set_system_appearance_callback(cb: Box<dyn FnMut(super::SystemAppearance) + Send>) {
        let lock = SYSTEM_APPEARANCE_CALLBACK.get_or_init(|| Mutex::new(None));
        *lock.lock().unwrap() = Some(cb);
    }

    pub fn set_lifecycle_callback(cb: Box<dyn FnMut(bool) + Send>) {
        let lock = LIFECYCLE_CALLBACK.get_or_init(|| Mutex::new(None));
        *lock.lock().unwrap() = Some(cb);
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeInitAppContext<'local>(
        mut env: EnvUnowned<'local>,
        class: JClass<'local>,
        app_context: JObject<'local>,
    ) {
        let outcome = env.with_env(|env| -> Result<(), JniError> {
            if !app_context.is_null() {
                let vm = env.get_java_vm()?;
                let global = env.new_global_ref(&app_context)?;
                let lock = APP_CONTEXT.get_or_init(|| Mutex::new(None));
                *lock.lock().unwrap() = Some((vm, global));
            }
            if class.is_null() {
                return Err(JniError::NullPtr("HarmoniaBridge class reference is null"));
            }
            let loader = class.get_class_loader(env).or_else(|err| {
                if env.exception_check() {
                    env.exception_catch()?;
                }
                Err(err)
            })?;
            if loader.is_null() {
                return Err(JniError::NullPtr("HarmoniaBridge ClassLoader is null"));
            }
            let global_loader = env.new_global_ref(&loader)?;
            let loader_lock = APP_CLASS_LOADER.get_or_init(|| Mutex::new(None));
            *loader_lock.lock().unwrap() = Some(global_loader);
            if let Some(err_lock) = APP_CLASS_LOADER_ERROR.get() {
                *err_lock.lock().unwrap() = None;
            }
            Ok(())
        });
        match outcome.into_outcome() {
            Outcome::Ok(()) => {}
            Outcome::Err(err) => {
                let msg = format!(
                    "HarmoniaBridge.nativeInitAppContext failed to cache ClassLoader: {err}"
                );
                let err_lock = APP_CLASS_LOADER_ERROR.get_or_init(|| Mutex::new(None));
                *err_lock.lock().unwrap() = Some(msg.clone());
                eprintln!("{msg}");
            }
            Outcome::Panic(_) => {
                let msg = "HarmoniaBridge.nativeInitAppContext panicked while caching ClassLoader"
                    .to_string();
                let err_lock = APP_CLASS_LOADER_ERROR.get_or_init(|| Mutex::new(None));
                *err_lock.lock().unwrap() = Some(msg.clone());
                eprintln!("{msg}");
            }
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnForegroundChanged<
        'local,
    >(
        _env: EnvUnowned<'local>,
        _class: JClass<'local>,
        foreground: bool,
    ) {
        let is_fg = foreground;
        if let Some(lock) = LIFECYCLE_CALLBACK.get() {
            if let Some(cb) = lock.lock().unwrap().as_mut() {
                cb(is_fg);
            }
        }
    }

    fn publish_safe_insets(next: SafeAreaInsets) {
        *LAST_INSETS.lock().unwrap() = next;
        if let Some(lock) = INSETS_CALLBACK.get() {
            if let Some(cb) = lock.lock().unwrap().as_mut() {
                cb(next);
            }
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnSafeInsets<'local>(
        _env: EnvUnowned<'local>,
        _class: JClass<'local>,
        top: f32,
        bottom: f32,
        left: f32,
        right: f32,
    ) {
        let prev_ime = LAST_INSETS.lock().unwrap().ime_bottom;
        let next = SafeAreaInsets {
            top: top.max(0.0),
            bottom: bottom.max(0.0),
            left: left.max(0.0),
            right: right.max(0.0),
            ime_bottom: prev_ime,
        };
        publish_safe_insets(next);
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnSystemInsets<'local>(
        _env: EnvUnowned<'local>,
        _class: JClass<'local>,
        top: f32,
        bottom: f32,
        left: f32,
        right: f32,
        ime_bottom: f32,
    ) {
        let next = SafeAreaInsets {
            top: top.max(0.0),
            bottom: bottom.max(0.0),
            left: left.max(0.0),
            right: right.max(0.0),
            ime_bottom: ime_bottom.max(0.0),
        };
        publish_safe_insets(next);
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnFontScale<'local>(
        _env: EnvUnowned<'local>,
        _class: JClass<'local>,
        font_scale: f32,
    ) {
        let normalized = super::normalize_font_scale(font_scale);
        *LAST_FONT_SCALE.lock().unwrap() = normalized;
        if let Some(lock) = FONT_SCALE_CALLBACK.get() {
            if let Some(cb) = lock.lock().unwrap().as_mut() {
                cb(normalized);
            }
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnSystemAppearance<
        'local,
    >(
        _env: EnvUnowned<'local>,
        _class: JClass<'local>,
        is_dark: bool,
        reduced_motion: bool,
    ) {
        let next = super::SystemAppearance {
            is_dark,
            reduced_motion,
        };
        *LAST_SYSTEM_APPEARANCE.lock().unwrap() = next;
        if let Some(lock) = SYSTEM_APPEARANCE_CALLBACK.get() {
            if let Some(cb) = lock.lock().unwrap().as_mut() {
                cb(next);
            }
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnQrScanned<'local>(
        mut env: EnvUnowned<'local>,
        _class: JClass<'local>,
        payload: JString<'local>,
    ) {
        let _ = env.with_env(|env| -> Result<(), JniError> {
            if !payload.is_null() {
                let text = payload.mutf8_chars(env)?.to_str().to_string();
                super::dispatch_qr_event(super::QrEvent::Scanned {
                    raw: text,
                    from_deep_link: false,
                });
            }
            Ok(())
        });
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnDeepLink<'local>(
        mut env: EnvUnowned<'local>,
        _class: JClass<'local>,
        uri: JString<'local>,
    ) {
        let _ = env.with_env(|env| -> Result<(), JniError> {
            if !uri.is_null() {
                let text = uri.mutf8_chars(env)?.to_str().to_string();
                super::dispatch_qr_event(super::QrEvent::Scanned {
                    raw: text,
                    from_deep_link: true,
                });
            }
            Ok(())
        });
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnQrScanCancelled<
        'local,
    >(
        _env: EnvUnowned<'local>,
        _class: JClass<'local>,
    ) {
        super::dispatch_qr_event(super::QrEvent::Cancelled);
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnQrScanError<'local>(
        mut env: EnvUnowned<'local>,
        _class: JClass<'local>,
        message: JString<'local>,
    ) {
        let _ = env.with_env(|env| -> Result<(), JniError> {
            let text = if message.is_null() {
                String::new()
            } else {
                message.mutf8_chars(env)?.to_str().to_string()
            };
            super::dispatch_qr_event(super::QrEvent::Error(text));
            Ok(())
        });
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnImagePicked<'local>(
        mut env: EnvUnowned<'local>,
        _class: JClass<'local>,
        path: JString<'local>,
    ) {
        let _ = env.with_env(|env| -> Result<(), JniError> {
            if !path.is_null() {
                let text = path.mutf8_chars(env)?.to_str().to_string();
                super::dispatch_image_pick_event(super::ImagePickEvent::Picked(text));
            } else {
                super::dispatch_image_pick_event(super::ImagePickEvent::Cancelled);
            }
            Ok(())
        });
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnImagePickCancelled<
        'local,
    >(
        _env: EnvUnowned<'local>,
        _class: JClass<'local>,
    ) {
        super::dispatch_image_pick_event(super::ImagePickEvent::Cancelled);
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnImagePickError<
        'local,
    >(
        mut env: EnvUnowned<'local>,
        _class: JClass<'local>,
        message: JString<'local>,
    ) {
        let _ = env.with_env(|env| -> Result<(), JniError> {
            let text = if message.is_null() {
                String::new()
            } else {
                message.mutf8_chars(env)?.to_str().to_string()
            };
            super::dispatch_image_pick_event(super::ImagePickEvent::Error(text));
            Ok(())
        });
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnSafScanComplete<
        'local,
    >(
        mut env: EnvUnowned<'local>,
        _class: JClass<'local>,
        tree_uri: JString<'local>,
        folder_name: JString<'local>,
        tracks_json: JString<'local>,
    ) {
        let _ = env.with_env(|env| -> Result<(), JniError> {
            let tree = if tree_uri.is_null() {
                String::new()
            } else {
                tree_uri.mutf8_chars(env)?.to_str().to_string()
            };
            let folder = if folder_name.is_null() {
                String::new()
            } else {
                folder_name.mutf8_chars(env)?.to_str().to_string()
            };
            let json = if tracks_json.is_null() {
                "[]".to_string()
            } else {
                tracks_json.mutf8_chars(env)?.to_str().to_string()
            };
            super::dispatch_saf_scan_event(super::SafScanEvent::Complete {
                tree_uri: tree,
                folder_name: folder,
                tracks_json: json,
            });
            Ok(())
        });
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnSafScanError<'local>(
        mut env: EnvUnowned<'local>,
        _class: JClass<'local>,
        message: JString<'local>,
    ) {
        let _ = env.with_env(|env| -> Result<(), JniError> {
            let text = if message.is_null() {
                String::new()
            } else {
                message.mutf8_chars(env)?.to_str().to_string()
            };
            super::dispatch_saf_scan_event(super::SafScanEvent::Error(text));
            Ok(())
        });
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnSafFolderCancelled<
        'local,
    >(
        _env: EnvUnowned<'local>,
        _class: JClass<'local>,
    ) {
        super::dispatch_saf_scan_event(super::SafScanEvent::Cancelled);
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnPlaybackEvent<
        'local,
    >(
        mut env: EnvUnowned<'local>,
        _class: JClass<'local>,
        event: JString<'local>,
        position_ms: i64,
    ) {
        let _ = env.with_env(|env| -> Result<(), JniError> {
            let text = event.mutf8_chars(env)?.to_str().to_string();
            if let Some(lock) = AUDIO_EVENT_CALLBACK.get() {
                if let Some(cb) = lock.lock().unwrap().as_mut() {
                    cb(text, position_ms);
                }
            }
            Ok(())
        });
    }

    #[cfg(not(feature = "lite"))]
    fn open_stream_jni_impl<'local>(
        mut env: EnvUnowned<'local>,
        track_id: JString<'local>,
        url: JString<'local>,
        token: JString<'local>,
        gen: i64,
        open_token: i64,
    ) -> i64 {
        if gen <= 0 {
            return -1;
        }
        let outcome = env.with_env(|env| -> Result<i64, JniError> {
            let tid = if track_id.is_null() {
                String::new()
            } else {
                track_id.mutf8_chars(env)?.to_str().to_string()
            };
            let stream_url = if url.is_null() {
                String::new()
            } else {
                url.mutf8_chars(env)?.to_str().to_string()
            };
            let bearer = if token.is_null() {
                String::new()
            } else {
                token.mutf8_chars(env)?.to_str().to_string()
            };
            let open_tok = if open_token > 0 { open_token as u64 } else { 0 };
            match crate::stream_cache::open_stream_session_cancellable(
                &tid,
                &stream_url,
                &bearer,
                gen as u64,
                open_tok,
            ) {
                Ok(session_id) => Ok(session_id as i64),
                Err(err) => Ok(err.to_jni_open_code()),
            }
        });
        match outcome.into_outcome() {
            Outcome::Ok(v) => v,
            Outcome::Err(e) => {
                crate::stream_cache::record_last_stream_error(format!("JNI open error: {e}"));
                -1
            }
            Outcome::Panic(_) => {
                crate::stream_cache::record_last_stream_error("JNI open panicked");
                -1
            }
        }
    }

    #[cfg(not(feature = "lite"))]
    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeStreamOpen<'local>(
        env: EnvUnowned<'local>,
        _class: JClass<'local>,
        track_id: JString<'local>,
        url: JString<'local>,
        token: JString<'local>,
        gen: i64,
    ) -> i64 {
        open_stream_jni_impl(env, track_id, url, token, gen, 0)
    }

    #[cfg(not(feature = "lite"))]
    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeStreamOpenCancellable<
        'local,
    >(
        env: EnvUnowned<'local>,
        _class: JClass<'local>,
        track_id: JString<'local>,
        url: JString<'local>,
        token: JString<'local>,
        gen: i64,
        open_token: i64,
    ) -> i64 {
        open_stream_jni_impl(env, track_id, url, token, gen, open_token)
    }

    #[cfg(not(feature = "lite"))]
    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeStreamCancelOpen<
        'local,
    >(
        _env: EnvUnowned<'local>,
        _class: JClass<'local>,
        open_token: i64,
    ) {
        if open_token > 0 {
            crate::stream_cache::cancel_stream_open(open_token as u64);
        }
    }

    #[cfg(not(feature = "lite"))]
    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeStreamLastError<
        'local,
    >(
        mut env: EnvUnowned<'local>,
        _class: JClass<'local>,
    ) -> JString<'local> {
        let msg = crate::stream_cache::last_stream_error();
        let outcome =
            env.with_env(|env| -> Result<JString<'local>, JniError> { env.new_string(&msg) });
        match outcome.into_outcome() {
            Outcome::Ok(s) => s,
            Outcome::Err(_) | Outcome::Panic(_) => JString::null(),
        }
    }

    #[cfg(not(feature = "lite"))]
    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeStreamInfo<'local>(
        mut env: EnvUnowned<'local>,
        _class: JClass<'local>,
        session_id: i64,
    ) -> JString<'local> {
        let payload = if session_id > 0 {
            crate::stream_cache::stream_session_info(session_id as u64)
                .map(|(q, fmt)| format!("{q}\n{fmt}"))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let outcome =
            env.with_env(|env| -> Result<JString<'local>, JniError> { env.new_string(&payload) });
        match outcome.into_outcome() {
            Outcome::Ok(s) => s,
            Outcome::Err(_) | Outcome::Panic(_) => JString::null(),
        }
    }

    #[cfg(not(feature = "lite"))]
    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeStreamSize<'local>(
        _env: EnvUnowned<'local>,
        _class: JClass<'local>,
        session_id: i64,
    ) -> i64 {
        if session_id <= 0 {
            return -1;
        }
        match crate::stream_cache::stream_session_size(session_id as u64) {
            Ok(len) => i64::try_from(len).unwrap_or(-1),
            Err(_) => -1,
        }
    }

    #[cfg(not(feature = "lite"))]
    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeStreamReadAt<'local>(
        mut env: EnvUnowned<'local>,
        _class: JClass<'local>,
        session_id: i64,
        gen: i64,
        position: i64,
        buffer: JByteArray<'local>,
        offset: i32,
        size: i32,
    ) -> i32 {
        if session_id <= 0 || gen <= 0 || position < 0 || offset < 0 || size < 0 {
            return -1;
        }
        if size == 0 {
            return 0;
        }
        let outcome = env.with_env(|env| -> Result<i32, JniError> {
            if buffer.is_null() {
                return Ok(-1);
            }
            let buf_len = buffer.len(env)?;
            let off_usize = offset as usize;
            let size_usize = size as usize;
            if off_usize > buf_len || size_usize > buf_len - off_usize {
                return Ok(-1);
            }
            let capped = size_usize.min(4 * 1024 * 1024);
            let mut tmp = vec![0u8; capped];
            match crate::stream_cache::stream_session_read_at(
                session_id as u64,
                gen as u64,
                position as u64,
                &mut tmp,
            ) {
                Ok(0) => Ok(-1),
                Ok(n) => {
                    let signed =
                        unsafe { std::slice::from_raw_parts(tmp.as_ptr() as *const i8, n) };
                    buffer.set_region(env, offset, signed)?;
                    Ok(n as i32)
                }
                Err(err) if err.is_cancelled_or_closed() => Ok(-1),
                Err(err) => {
                    crate::stream_cache::record_last_stream_error(format!(
                        "read_at(sid={session_id}, pos={position}): {err}"
                    ));
                    Ok(-2)
                }
            }
        });
        match outcome.into_outcome() {
            Outcome::Ok(v) => v,
            Outcome::Err(_) | Outcome::Panic(_) => -2,
        }
    }

    #[cfg(not(feature = "lite"))]
    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeStreamClose<'local>(
        _env: EnvUnowned<'local>,
        _class: JClass<'local>,
        session_id: i64,
    ) {
        if session_id > 0 {
            crate::stream_cache::stream_session_close(session_id as u64);
        }
    }

    // NDK <27 libc++_static lacks `std::__ndk1::__hash_memory(const void*, size_t)`
    // referenced by prebuilt skia-bindings binaries compiled against NDK >=27.
    #[cfg(harmonia_ndk_hash_memory_shim)]
    #[no_mangle]
    pub unsafe extern "C" fn _ZNSt6__ndk113__hash_memoryEPKvm(ptr: *const u8, len: usize) -> usize {
        if ptr.is_null() || len == 0 {
            return 0;
        }
        let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for &b in bytes {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h ^= h >> 33;
        h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
        h ^= h >> 33;
        h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        (h ^ (h >> 33)) as usize
    }
    #[cfg(not(feature = "lite"))]
    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnNetworkChanged<
        'local,
    >(
        mut env: EnvUnowned<'local>,
        _class: JClass<'local>,
        kind: JString<'local>,
    ) {
        let _ = env.with_env(|env| -> Result<(), JniError> {
            let text = kind.mutf8_chars(env)?.to_str().to_string();
            super::dispatch_network_changed(text);
            Ok(())
        });
    }

    #[cfg(feature = "lite")]
    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnNetworkChanged<
        'local,
    >(
        _env: EnvUnowned<'local>,
        _class: JClass<'local>,
        _kind: JString<'local>,
    ) {
    }

    #[cfg(not(feature = "lite"))]
    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnTailscaleStatusChanged<
        'local,
    >(
        mut env: EnvUnowned<'local>,
        _class: JClass<'local>,
        status_json: JString<'local>,
    ) {
        let _ = env.with_env(|env| -> Result<(), JniError> {
            let text = if status_json.is_null() {
                String::new()
            } else {
                status_json.mutf8_chars(env)?.to_str().to_string()
            };
            let status = super::parse_tailscale_status_json(&text);
            super::dispatch_tailscale_status(status);
            Ok(())
        });
    }

    #[cfg(feature = "lite")]
    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnTailscaleStatusChanged<
        'local,
    >(
        _env: EnvUnowned<'local>,
        _class: JClass<'local>,
        _status_json: JString<'local>,
    ) {
    }

    #[cfg(not(feature = "lite"))]
    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnStreamInfo<'local>(
        mut env: EnvUnowned<'local>,
        _class: JClass<'local>,
        track_id: JString<'local>,
        quality: JString<'local>,
        format: JString<'local>,
    ) {
        let _ = env.with_env(|env| -> Result<(), JniError> {
            let tid = track_id.mutf8_chars(env)?.to_str().to_string();
            let q = quality.mutf8_chars(env)?.to_str().to_string();
            let fmt = format.mutf8_chars(env)?.to_str().to_string();
            super::dispatch_stream_info(tid, q, fmt);
            Ok(())
        });
    }

    #[cfg(feature = "lite")]
    #[no_mangle]
    pub extern "system" fn Java_dev_harmonia_android_HarmoniaBridge_nativeOnStreamInfo<'local>(
        _env: EnvUnowned<'local>,
        _class: JClass<'local>,
        _track_id: JString<'local>,
        _quality: JString<'local>,
        _format: JString<'local>,
    ) {
    }
}

#[cfg(not(target_os = "android"))]
mod imp {
    use super::SafeAreaInsets;

    pub fn launch_qr_scanner() {}
    pub fn launch_image_picker() {}
    pub fn launch_saf_folder_picker() {}
    pub fn rescan_saf_folder() {}
    pub fn restore_saf_folder() {}

    pub fn query_tailscale_status() -> super::AndroidTailscaleStatus {
        super::AndroidTailscaleStatus::default()
    }

    pub fn open_or_connect_tailscale() -> bool {
        false
    }

    pub fn set_tailscale_status_callback(
        _cb: Box<dyn FnMut(super::AndroidTailscaleStatus) + Send>,
    ) {
    }

    #[allow(clippy::too_many_arguments)]
    pub fn audio_play(
        _stream_url: &str,
        _token: &str,
        _track_id: &str,
        _title: &str,
        _artist: &str,
        _album: &str,
        _artwork_url: &str,
        _duration_ms: i64,
        _volume: f32,
    ) {
    }

    pub fn audio_pause() {}
    pub fn audio_resume() {}
    pub fn audio_stop() {}
    pub fn audio_seek_ms(_position_ms: i64) {}
    pub fn audio_set_volume(_volume: f32) {}
    pub fn audio_switch_quality(
        _stream_url: &str,
        _token: &str,
        _track_id: &str,
        _position_ms: i64,
    ) {
    }

    pub fn current_safe_insets() -> SafeAreaInsets {
        SafeAreaInsets {
            top: 24.0,
            bottom: 16.0,
            left: 0.0,
            right: 0.0,
            ime_bottom: 0.0,
        }
    }

    pub fn current_font_scale() -> f32 {
        1.0
    }

    pub fn current_system_appearance() -> super::SystemAppearance {
        super::SystemAppearance::default()
    }

    pub fn notify_system_bar_appearance(_is_light: bool) {}

    pub fn set_audio_event_callback(_cb: Box<dyn FnMut(String, i64) + Send>) {}
    pub fn set_insets_callback(_cb: Box<dyn FnMut(SafeAreaInsets) + Send>) {}
    pub fn set_font_scale_callback(_cb: Box<dyn FnMut(f32) + Send>) {}
    pub fn set_system_appearance_callback(_cb: Box<dyn FnMut(super::SystemAppearance) + Send>) {}
    pub fn set_lifecycle_callback(_cb: Box<dyn FnMut(bool) + Send>) {}
}

pub use imp::*;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn qr_event_hub_buffers_cold_start_deep_link_until_callback_registered() {
        let mut hub: EventHub<QrEvent> = EventHub::new();
        hub.dispatch(QrEvent::Scanned {
            raw: "harmonia://pair?payload=abc".into(),
            from_deep_link: true,
        });
        hub.dispatch(QrEvent::Cancelled);

        let received = Arc::new(Mutex::new(Vec::new()));
        let rec_clone = received.clone();
        hub.set_callback(Box::new(move |ev| {
            rec_clone.lock().unwrap().push(ev);
        }));

        let flushed = received.lock().unwrap().clone();
        assert_eq!(
            flushed,
            vec![
                QrEvent::Scanned {
                    raw: "harmonia://pair?payload=abc".into(),
                    from_deep_link: true,
                },
                QrEvent::Cancelled,
            ]
        );

        hub.dispatch(QrEvent::Error("Camera error".into()));
        assert_eq!(received.lock().unwrap().len(), 3);
    }

    #[test]
    fn parses_tailscale_status_json_valid_and_fallback() {
        let parsed = parse_tailscale_status_json(
            r#"{"installed":true,"vpn_active":true,"tailscale_ip":"100.78.60.25","active_network":"wifi"}"#,
        );
        assert_eq!(
            parsed,
            AndroidTailscaleStatus {
                installed: true,
                vpn_active: true,
                tailscale_ip: Some("100.78.60.25".to_string()),
                active_network: "wifi".to_string(),
            }
        );

        let inactive = parse_tailscale_status_json(
            r#"{"installed":true,"vpn_active":false,"tailscale_ip":null,"active_network":"cellular"}"#,
        );
        assert_eq!(
            inactive,
            AndroidTailscaleStatus {
                installed: true,
                vpn_active: false,
                tailscale_ip: None,
                active_network: "cellular".to_string(),
            }
        );

        assert_eq!(
            parse_tailscale_status_json("not json"),
            AndroidTailscaleStatus::default()
        );
        assert_eq!(
            parse_tailscale_status_json(""),
            AndroidTailscaleStatus::default()
        );
    }
}
