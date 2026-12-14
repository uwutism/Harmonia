# Harmonia Android Secure Storage JNI ClassLoader Fix Report

## 1. Fix Status & Reconciliation of Prior Reports

- **Was the fix already present in the working tree?** **Yes.**
- Inspecting the actual working tree resolves the apparent discrepancy between the two prior reports:
  - [ANDROID_SECURE_STORAGE_JNI_DIAGNOSTIC_REPORT.md](file:///D:/harmonia/docs/ANDROID_SECURE_STORAGE_JNI_DIAGNOSTIC_REPORT.md) (`2026-11-26 15:31:28`) documented the pre-fix state of [android/src/bridge.rs](file:///D:/harmonia/android/src/bridge.rs) (`load_app_class` calling `LoaderContext::FromObject(ctx)`).
  - The `APP_CLASS_LOADER` fix was applied to [android/src/bridge.rs](file:///D:/harmonia/android/src/bridge.rs) at `2026-11-26 15:37:01` (`23,694` bytes), prior to [API_MISSING_TOKEN_DIAGNOSTIC_REPORT.md](file:///D:/harmonia/docs/API_MISSING_TOKEN_DIAGNOSTIC_REPORT.md) (`2026-11-26 15:45:38`).
  - Meanwhile, the previously compiled Android native library (`D:\harmonia\android\app\src\main\jniLibs\arm64-v8a\libharmonia_android.so`, `375,647,680` bytes, `2026-11-26 14:55:03`) and APK (`D:\harmonia\android\app\build\outputs\apk\debug\app-debug.apk`, `86,770,839` bytes, `2026-11-26 14:55:59`) predate the `bridge.rs` edit.
- Because the audit confirmed the implementation in [android/src/bridge.rs](file:///D:/harmonia/android/src/bridge.rs) already satisfies every required item cleanly, **no code changes were made during this audit/validation pass**.

---

## 2. Exact Source Audit ([android/src/bridge.rs](file:///D:/harmonia/android/src/bridge.rs))

1. **JNI `0.22.4` imports & cached statics** ([bridge.rs:71-89](file:///D:/harmonia/android/src/bridge.rs#L71-L89)):
   - Imports `JClassLoader` and `Outcome` from `jni` `0.22.4`.
   - Defines:
     - `static APP_CONTEXT: OnceLock<Mutex<Option<(JavaVM, Global<JObject<'static>>)>>>` — **preserved** as the `Application` context reference (passed from `HarmoniaBridge.initAppContext(applicationContext)`, never retaining an `Activity`).
     - `static APP_CLASS_LOADER: OnceLock<Mutex<Option<Global<JClassLoader<'static>>>>>` — caches the APK's application `ClassLoader`.
     - `static APP_CLASS_LOADER_ERROR: OnceLock<Mutex<Option<String>>>` — records any initialization failure inside `nativeInitAppContext` instead of silently ignoring it.

2. **Caching via `class.get_class_loader(env)` in `Java_dev_harmonia_android_HarmoniaBridge_nativeInitAppContext`** ([bridge.rs:422-473](file:///D:/harmonia/android/src/bridge.rs#L422-L473)):
   - Continues storing `(vm, global)` for `app_context` into `APP_CONTEXT` when `!app_context.is_null()` (`lines 429-434`).
   - Validates `!class.is_null()` (`lines 435-437`).
   - Invokes `class.get_class_loader(env)` on the JNI-supplied `HarmoniaBridge` `JClass` (`line 438`). If a Java exception is thrown, `.or_else(...)` checks `env.exception_check()` and calls `env.exception_catch()?` (`lines 439-442`) so the pending JVM exception is cleared and captured cleanly before propagating `Err`.
   - Rejects null loader results with `Err(JniError::NullPtr("HarmoniaBridge ClassLoader is null"))` (`lines 444-446`).
   - Promotes the local `JClassLoader` to `Global<JClassLoader<'static>>` via `env.new_global_ref(&loader)?`, stores it in `APP_CLASS_LOADER`, and clears any prior `APP_CLASS_LOADER_ERROR` (`lines 447-452`).
   - Inspects `outcome.into_outcome()` (`lines 455-472`) so `Outcome::Err` and `Outcome::Panic` are stored in `APP_CLASS_LOADER_ERROR` and written to `stderr` (`RustStdoutStderr` in Logcat) rather than silently discarded.

3. **`load_app_class` resolution and `ctx.getClassLoader()` fallback** ([bridge.rs:128-193](file:///D:/harmonia/android/src/bridge.rs#L128-L193)):
   - **Primary path (`APP_CLASS_LOADER` present, `lines 133-152`):** Locks `APP_CLASS_LOADER`, borrows `&JClassLoader<'static>` from the `Global`, creates a frame-local `JClassLoader<'local>` via `env.new_local_ref(loader_ref)?`, drops the mutex guard before calling Java, and resolves via `LoaderContext::Loader(&loader).load_class(env, binary_name, true)`.
   - **Early-call fallback (`APP_CLASS_LOADER` not yet populated, `lines 154-176`):** Checks `!ctx.is_null()`, calls Java **`Context#getClassLoader()`** via `env.call_method(ctx, jni_str!("getClassLoader"), jni_sig!(() -> java.lang.ClassLoader), &[])`, catches/clears any pending Java exception via `env.exception_catch()?`, casts non-null results via `env.cast_local::<JClassLoader>(loader_obj)?`, and calls `LoaderContext::Loader(&loader).load_class(env, binary_name, true)` (never falling back to `LoaderContext::FromObject(ctx)` or `BootClassLoader`/`FindClass`).
   - **Missing-loader handling (`lines 178-192`):** Logs any prior `APP_CLASS_LOADER_ERROR` to `stderr` and returns an explicit `JniError::NullPtr(...)` distinguishing null context from null `Context.getClassLoader()`.

---

## 3. JNI `ClassLoader` Ownership & Thread-Safety Details

- **Global reference lifetime & `Send + Sync` safety:** In `jni` `0.22.4` (`refs/global.rs`), `Global<JClassLoader<'static>>` owns a JNI `NewGlobalRef` tied to the JVM process lifetime (not any local JNI frame or `Env`), and implements `Send + Sync + 'static`. Storing it in `OnceLock<Mutex<Option<Global<JClassLoader<'static>>>>>` allows safe concurrent access from `android_main`, multi-threaded Tokio worker threads (`PairingController::submit_qr` / `poll_and_complete`), and Java callbacks.
- **Zero lock hold across JNI/Java execution:** `load_app_class` holds the `APP_CLASS_LOADER` mutex only for the fast `env.new_local_ref(loader_ref)?` call and releases the `MutexGuard` before invoking `LoaderContext::Loader(&loader).load_class(...)`, avoiding lock-order inversion or deadlock if Java class initialization triggers callbacks.
- **Safe `GlobalRef` cleanup on re-initialization:** `HarmoniaActivity` invokes `HarmoniaBridge.initAppContext` in `onCreate`, `onNewIntent`, and `onStart` on the JVM main thread. Because that thread is attached to ART, overwriting `Some(global_loader)` in `APP_CLASS_LOADER` drops any previous `Global` cleanly on an attached thread (avoiding unattached-thread drop warnings/attach overhead).
- **Exception hygiene across threads:**
  - `nativeInitAppContext` catches/clears Java exceptions from `class.get_class_loader(env)` via `env.exception_catch()?`, preventing a pending Java exception from leaking back into `HarmoniaActivity.onCreate` / `onStart` while preserving full `CaughtJavaException` diagnostics in `APP_CLASS_LOADER_ERROR` and `stderr`.
  - `load_app_class` catches/clears exceptions from `ctx.getClassLoader()`, and `LoaderContext::Loader` internally uses `jni_try!` (`jni-0.22.4/src/refs/loader_context.rs:125-166`) to clear and map class-resolution/linkage/initializer exceptions into typed `jni::errors::Error` variants (`NoClassDefFound`, `LinkageError`, `ExceptionInInitializer`, `SecurityViolation`, `NoMemory`).
  - `with_android_context` (`bridge.rs:97-126`) uses `JavaVM::attach_current_thread` with `PreCheckPostCatch`, ensuring `AttachGuard::detach_with_catch_and_throw` catches any remaining exceptions from `call_static_method` / `keystore_*` before returning `StorageError::Unavailable`.

---

## 4. Validation Commands & Actual Results

All validation commands ran offline and locked from `D:\harmonia\android` (with `.\scripts\android-env.ps1` providing `JAVA_HOME`, `ANDROID_HOME`, `ANDROID_SDK_ROOT`, `ANDROID_NDK_HOME`, and `ANDROID_JAR`) against the unchanged working-tree `bridge.rs`:

1. **Android formatting check:**
   - Command: `cargo fmt --check`
   - Result: **PASS (`exit=0`)**, no formatting diffs.

2. **All-targets host compile check (`D:\harmonia\android`):**
   - Command: `cargo check --all-targets --offline --locked`
   - Result: **PASS (`exit=0`)**, `Finished 'dev' profile [unoptimized + debuginfo] target(s) in 16.22s`.

3. **Android `arm64-v8a` JNI/NDK target compile check (`#[cfg(target_os = "android")]` + `android-app`):**
   - Command: `cargo ndk -t arm64-v8a check --lib --features android-app --offline --locked`
   - Result: **PASS (`exit=0`)**, `Building arm64-v8a (aarch64-linux-android)`, `Finished 'dev' profile [unoptimized + debuginfo] target(s) in 1.09s`.

4. **Android unit & core test suites:**
   - Command: `cargo test --offline --locked`
   - Result: **PASS (`exit=0`)** (`Finished 'test' profile [unoptimized + debuginfo] target(s) in 3m 30s`):
     - `src\lib.rs` unit tests: **7 passed, 0 failed** (`qr_event_hub_buffers_cold_start_deep_link_until_callback_registered`, 4 `qr_event_tests::*`, 2 `crypto_v2::qr_pairing_tests::*`).
     - `src\bin\android_preview.rs`: **0 tests** (0 failed).
     - `tests\android_core_tests.rs`: **12 passed, 0 failed** (`playback_state_queue_reorder_shuffle_repeat_and_seek`, `tls_schemes_rejected_with_localized_errors_without_downgrade`, `pairing_qr_validation_accepts_v2_and_rejects_invalid_or_expired`, `ws_sync_handle_cancels_cleanly_and_prevents_duplicates`, `crypto_v2_delivery_roundtrip_and_aad_ciphertext_rejection`, `websocket_bearer_auth_and_revision_dedup`, `russian_default_plurals_and_locale_persistence`, `pairing_controller_v2_1_header_only_retry_and_save_before_ack`, `http_range_stream_auth_seek_and_symphonia_decode`, `sealed_host_vault_roundtrip_tamper_detection_and_clear`, `local_cache_snapshot_and_bounded_lru_eviction`, `background_playback_queue_and_lifecycle_work_without_ui_loop`).
     - Doc-tests: **0 tests** (0 failed).

---

## 5. Remaining Limitations

- **Unbuilt APK / not yet runtime-tested on device:** Per instructions, `libharmonia_android.so` and `app-debug.apk` were **not** rebuilt or installed on the phone yet. The device currently still runs the `14:55` pre-fix build; on-device verification of `KeystoreSecureStorage` resolution from Tokio worker threads remains pending until an authorized APK build & install.
- **Host test compilation uses `#[cfg(not(target_os = "android"))]` stubs:** `cargo test` verifies Rust core/pairing/storage/bridge-hub behavior on Windows using the non-Android `mod imp` stub, while the JNI `#[cfg(target_os = "android")]` path was verified statically via `cargo ndk -t arm64-v8a check --lib --features android-app --offline --locked` and `jni` `0.22.4` API audit (no ART/JVM runtime executes in host tests).
- **Separate out-of-scope observations:**
  - `call_bridge_void`, `audio_play`, `audio_seek_ms`, and `audio_set_volume` ([bridge.rs:295-401](file:///D:/harmonia/android/src/bridge.rs#L295-L401)) benefit automatically from the `load_app_class` fix on any thread, though their existing signatures return `()` and ignore errors (`let _ = with_android_context(...)`), left untouched to preserve strict scope.
  - Android `on_test_connection` / `refresh_all_async` behavior with an empty `bearer_token` (documented in [API_MISSING_TOKEN_DIAGNOSTIC_REPORT.md](file:///D:/harmonia/docs/API_MISSING_TOKEN_DIAGNOSTIC_REPORT.md)) lives in [android/src/lib.rs](file:///D:/harmonia/android/src/lib.rs) and was left untouched per strict scope.
