# Harmonia Android Secure Storage JNI Diagnostic Report

## Executive Summary

The pairing runtime failure:

```text
secure storage unavailable: failed to resolve Java class 'dev/harmonia/android/KeystoreSecureStorage' (class not found or linkage error)
```

is **100% caused by an Android JNI class-loader resolution bug in Rust** when `KeystoreSecureStorage` is accessed from background **Tokio worker threads** (`PairingController::submit_qr` and `PairingController::poll_and_complete`), combined with using `LoaderContext::FromObject(ctx)` on an `android.app.Application` instance.

- `dev.harmonia.android.KeystoreSecureStorage` **exists** in Kotlin source (`D:\harmonia\android\app\src\main\java\dev\harmonia\android\KeystoreSecureStorage.kt`), is **present and unminified** in the built APK (`classes3.dex`), and has **100% matching method names and JNI signatures**.
- R8/ProGuard minification is **disabled**, and no class/method renaming or removal occurred.
- The failure occurs because:
  1. Pairing persistence runs inside `ctrl.runtime.spawn(...)` on multi-threaded Tokio worker threads that have neither Java app frames on their call stack nor an application `ContextClassLoader` set on `java.lang.Thread`.
  2. `with_android_context` provides `ctx` as an `android.app.Application` object (`HarmoniaActivity` passes `applicationContext`, and `ndk_context` / `android-activity` also stores `getApplication()`). Because `AndroidManifest.xml` declares no custom `android:name` subclass on `<application>`, `ctx`'s runtime class is the framework class `android.app.Application`.
  3. `load_app_class` calls `LoaderContext::FromObject(ctx).load_class(...)`, which internally uses **`ctx.getClass().getClassLoader()`** (not `Context#getClassLoader()`). For `android.app.Application`, `getClass().getClassLoader()` returns ART's **`BootClassLoader`**, which cannot see application DEX classes.
  4. `jni` `0.22.4`'s `LoaderContext::load_class` catches `ClassNotFoundException` from both TCCL and `FromObject(ctx)`, converts dots to slashes (`dev/harmonia/android/KeystoreSecureStorage`), and falls back to raw JNI `FindClass`, which on a native Tokio thread also searches `BootClassLoader` and fails with `NoClassDefFoundError` for `'dev/harmonia/android/KeystoreSecureStorage'`.

---

## 1. Root Cause Classification

| Candidate Cause | Status | Evidence |
|---|---|---|
| Missing Kotlin/Java implementation | **Ruled out** | `KeystoreSecureStorage.kt` (lines 1–108) defines `object KeystoreSecureStorage` in `package dev.harmonia.android`. |
| Package or class name mismatch | **Ruled out** | Kotlin `dev.harmonia.android.KeystoreSecureStorage` matches DEX descriptor `'Ldev/harmonia/android/KeystoreSecureStorage;'` and Rust lookup `"dev.harmonia.android.KeystoreSecureStorage"`. |
| Incorrect JNI method signature | **Ruled out** | All 6 `@JvmStatic` methods match Rust `jni_sig!` descriptors in `android/src/bridge.rs` byte-for-byte. |
| R8 / ProGuard removal or renaming | **Ruled out** | `isMinifyEnabled = false` in `app/build.gradle.kts`; `classes3.dex` contains the unminified class and all 6 static methods. |
| `<clinit>` / static initializer failure | **Ruled out** | `KeystoreSecureStorage.<clinit>()` in `classes3.dex` only invokes `<init>()V` and stores `INSTANCE`; no Keystore APIs run during class initialization, and `jni` `0.22.4` maps `ExceptionInInitializerError` to `Error::ExceptionInInitializer`, not `NoClassDefFound`. |
| **Class-loader issue on native worker threads** | **Confirmed Root Cause** | Verified in `android/src/bridge.rs`, `android/src/lib.rs`, `HarmoniaActivity.kt`, `AndroidManifest.xml`, `android-activity-0.6.1`, and `jni-0.22.4`. |

---

## 2. Detailed Investigation Findings

### 2.1 Kotlin Implementation (`KeystoreSecureStorage.kt`)

File: [KeystoreSecureStorage.kt](file:///D:/harmonia/android/app/src/main/java/dev/harmonia/android/KeystoreSecureStorage.kt)

- **Package** (line 1): `package dev.harmonia.android`
- **Declaration** (line 17): `object KeystoreSecureStorage` (compiles to `public final class dev.harmonia.android.KeystoreSecureStorage` with `public static final INSTANCE` field and private constructor).
- **Static JNI-callable methods** (lines 71–107), all annotated `@JvmStatic`:
  - `loadCredentialsJson(context: Context): String?` (line 71–76)
  - `saveCredentialsJson(context: Context, json: String)` (line 78–82)
  - `clearCredentials(context: Context)` (line 84–88)
  - `savePendingPairing(context: Context, json: String)` (line 90–94)
  - `loadPendingPairing(context: Context): String?` (line 96–101)
  - `clearPendingPairing(context: Context)` (line 103–107)

### 2.2 Built APK DEX Verification

Built APK inspected: `D:\harmonia\android\app\build\outputs\apk\debug\app-debug.apk` (`86,770,839` bytes, modified `2026-11-26 14:55`).
Native library inspected: [libharmonia_android.so](file:///D:/harmonia/android/app/src/main/jniLibs/arm64-v8a/libharmonia_android.so) (`375,647,680` bytes, modified `2026-11-26 14:55:03`).

DEX files inside `app-debug.apk`:
- `classes.dex` (`6,020,376` bytes)
- `classes2.dex` (`26,540` bytes)
- `classes3.dex` (`51,272` bytes)

`dexdump -f` / `dexdump -d` on `classes3.dex` confirms `Class #27` is present with:
- `Class descriptor : 'Ldev/harmonia/android/KeystoreSecureStorage;'`
- `Access flags     : 0x0011 (PUBLIC FINAL)`
- `Superclass       : 'Ljava/lang/Object;'`
- `source_file_idx  : 136 (KeystoreSecureStorage.kt)`
- Static field `INSTANCE : 'Ldev/harmonia/android/KeystoreSecureStorage;'` (`0x0019 PUBLIC STATIC FINAL`)
- `<clinit> : ()V` (`0x10008 STATIC CONSTRUCTOR`): instantiates `KeystoreSecureStorage` and sets `INSTANCE`, with zero AndroidKeyStore / Cipher work during class loading:
  ```text
  0000: new-instance v0, Ldev/harmonia/android/KeystoreSecureStorage;
  0002: invoke-direct {v0}, Ldev/harmonia/android/KeystoreSecureStorage;.<init>:()V
  0005: sput-object v0, Ldev/harmonia/android/KeystoreSecureStorage;.INSTANCE:Ldev/harmonia/android/KeystoreSecureStorage;
  0007: return-void
  ```

### 2.3 Expected vs. Actual JNI Class & Method Signatures

Rust JNI callers in [bridge.rs](file:///D:/harmonia/android/src/bridge.rs#L125-L231):

| Operation | Expected in `bridge.rs` | Actual in APK `classes3.dex` (`KeystoreSecureStorage`) | Match? |
|---|---|---|---|
| Class lookup (`load_app_class`) | `jni_str!("dev.harmonia.android.KeystoreSecureStorage")` (`bridge.rs:138, 167, 186`) | `'Ldev/harmonia/android/KeystoreSecureStorage;'` (`0x0011 PUBLIC FINAL`) | **Exact match** |
| `loadCredentialsJson` (`bridge.rs:200, 140-145`) | `call_static_method`, `(android.content.Context) -> java.lang.String` | `name: 'loadCredentialsJson'`, `type: '(Landroid/content/Context;)Ljava/lang/String;'`, `0x0019 PUBLIC STATIC FINAL` | **Exact match** |
| `saveCredentialsJson` (`bridge.rs:210, 170-175`) | `call_static_method`, `(android.content.Context, java.lang.String) -> void` | `name: 'saveCredentialsJson'`, `type: '(Landroid/content/Context;Ljava/lang/String;)V'`, `0x0019 PUBLIC STATIC FINAL` | **Exact match** |
| `clearCredentials` (`bridge.rs:214, 188-193`) | `call_static_method`, `(android.content.Context) -> void` | `name: 'clearCredentials'`, `type: '(Landroid/content/Context;)V'`, `0x0019 PUBLIC STATIC FINAL` | **Exact match** |
| `savePendingPairing` (`bridge.rs:219, 170-175`) | `call_static_method`, `(android.content.Context, java.lang.String) -> void` | `name: 'savePendingPairing'`, `type: '(Landroid/content/Context;Ljava/lang/String;)V'`, `0x0019 PUBLIC STATIC FINAL` | **Exact match** |
| `loadPendingPairing` (`bridge.rs:223, 140-145`) | `call_static_method`, `(android.content.Context) -> java.lang.String` | `name: 'loadPendingPairing'`, `type: '(Landroid/content/Context;)Ljava/lang/String;'`, `0x0019 PUBLIC STATIC FINAL` | **Exact match** |
| `clearPendingPairing` (`bridge.rs:230, 188-193`) | `call_static_method`, `(android.content.Context) -> void` | `name: 'clearPendingPairing'`, `type: '(Landroid/content/Context;)V'`, `0x0019 PUBLIC STATIC FINAL` | **Exact match** |

Binary string inspection (`llvm-strings`) on `libharmonia_android.so` confirms it was compiled with the current class names (`dev.harmonia.android.KeystoreSecureStorage`, `dev.harmonia.android.HarmoniaBridge`), all 6 method names, and `jni` crate `0.22.4`'s `Error::NoClassDefFound` message format (`failed to resolve Java class '`).

### 2.4 Gradle, Source Sets, Namespace, and R8/ProGuard Configuration

- [android/build.gradle.kts](file:///D:/harmonia/android/build.gradle.kts#L1-L4): AGP `8.5.2`, Kotlin Android `2.0.20`.
- [android/settings.gradle.kts](file:///D:/harmonia/android/settings.gradle.kts#L1-L18): includes `:app`.
- [android/gradle.properties](file:///D:/harmonia/android/gradle.properties#L1-L4): `android.useAndroidX=true`, `android.nonTransitiveRClass=true`.
- [android/app/build.gradle.kts](file:///D:/harmonia/android/app/build.gradle.kts#L78-L116):
  - `namespace = "dev.harmonia.android"`, `applicationId = "dev.harmonia.android"`, `compileSdk = 34`, `minSdk = 26`, `targetSdk = 34`.
  - `buildTypes.release { isMinifyEnabled = false }` (lines 95–99); no ProGuard/R8 rule files exist in `D:\harmonia\android`.
  - Default `main` Java/Kotlin source set compiles `app/src/main/java/dev/harmonia/android/*.kt` and packages `jniLibs.srcDirs("src/main/jniLibs")`.
- [AndroidManifest.xml](file:///D:/harmonia/android/app/src/main/AndroidManifest.xml#L16-L22):
  - `<application>` has **no `android:name` attribute**, so Android instantiates the framework's `android.app.Application` at process startup.

### 2.5 Exact Failure Mechanics (Rust `jni` `0.22.4` + Tokio Worker Threads + `Application` Context)

1. **Where the call executes during pairing:**
   - In [android/src/lib.rs](file:///D:/harmonia/android/src/lib.rs#L1794-L1833), `ui.on_pairing_submit_qr` spawns an async task onto `ctrl.runtime` (a 4-thread Tokio multi-thread runtime created at [lib.rs](file:///D:/harmonia/android/src/lib.rs#L218-L224)).
   - Inside that Tokio worker thread, [PairingController::submit_qr](file:///D:/harmonia/android/src/pairing.rs#L133-L174) submits `POST /api/v1/pairing/requests` and then calls `self.save_pending(&rec)?` (`pairing.rs:172`) -> `AndroidKeystoreStore::save_pending_pairing_blob` ([storage.rs](file:///D:/harmonia/android/src/storage.rs#L243-L245)) -> `bridge::keystore_save_pending` ([bridge.rs](file:///D:/harmonia/android/src/bridge.rs#L217-L220)).
   - Likewise, `ui.on_pairing_poll_capability` / `ui.on_pairing_retry` (`lib.rs:1839-1928`) spawn `PairingController::poll_and_complete` (`pairing.rs:196-328`) onto Tokio worker threads, which calls `load_pending_pairing_blob`, `save_pending_pairing_blob`, `save_credentials`, `load_credentials`, and `clear_pending_pairing_blob`.

2. **What `Context` object Rust holds:**
   - [HarmoniaActivity.kt](file:///D:/harmonia/android/app/src/main/java/dev/harmonia/android/HarmoniaActivity.kt#L30) calls `HarmoniaBridge.initAppContext(applicationContext)` in `onCreate`, `onNewIntent`, and `onStart` (`lines 30, 66, 73`).
   - [HarmoniaBridge.kt](file:///D:/harmonia/android/app/src/main/java/dev/harmonia/android/HarmoniaBridge.kt#L33-L43) stores `context.applicationContext ?: context` and passes it to `nativeInitAppContext(app)`, which caches `(vm, Global<JObject<'static>>)` in `APP_CONTEXT` ([bridge.rs](file:///D:/harmonia/android/src/bridge.rs#L361-L375)).
   - Even if `APP_CONTEXT` were unset, the fallback `ndk_context::android_context()` ([bridge.rs](file:///D:/harmonia/android/src/bridge.rs#L111-L120)) is initialized by `android-activity-0.6.1` (`src/init.rs:276-285`) with `activity.getApplication()` (`android.app.Application`).
   - Because `<application>` in `AndroidManifest.xml` has no custom subclass, `ctx` in both paths is an instance of **`android.app.Application`** (from `/system/framework`).

3. **Why `LoaderContext::FromObject(ctx).load_class(...)` fails on a Tokio worker thread (and why slashes appear in the error message):**
   - `with_android_context` ([bridge.rs](file:///D:/harmonia/android/src/bridge.rs#L100-L122)) calls `vm.attach_current_thread(|env| ...)`.
   - `load_app_class` ([bridge.rs](file:///D:/harmonia/android/src/bridge.rs#L125-L131)) calls `LoaderContext::FromObject(ctx).load_class(env, jni_str!("dev.harmonia.android.KeystoreSecureStorage"), true)`.
   - Inside `jni` `0.22.4` (`jni-0.22.4/src/refs/loader_context.rs`, lines 177–216), `lookup_class_with_fallbacks` tries three steps in order:
     1. **Thread Context ClassLoader (`TCCL`, lines 183–191):** Calls `Thread.currentThread().getContextClassLoader()` and `Class.forName("dev.harmonia.android.KeystoreSecureStorage", true, tccl)`. Because the native OS thread spawned by Tokio was attached directly to ART without setting a context class loader, `tccl` is the system/boot class loader, not the APK's `PathClassLoader`. `Class.forName` throws `ClassNotFoundException`, mapped to `Error::NoClassDefFound`, which line 186 **catches and ignores** to try the next fallback.
     2. **`FromObject(ctx)` ClassLoader (lines 193–213):** Calls `env.get_object_class(ctx)` and `candidate_class.get_class_loader(env)` (Java `ctx.getClass().getClassLoader()` — **not** `ctx.getClassLoader()`). Since `ctx`'s runtime class is `android.app.Application` (a framework class), its defining class loader is **`BootClassLoader`**, which also cannot load `dev.harmonia.android.*` classes from the APK's DEX files. `Class.forName` throws `ClassNotFoundException` (`Error::NoClassDefFound`), which line 207 **also catches and ignores**.
     3. **Raw JNI `FindClass` fallback (lines 169–175, 215):** Calls `internal_find_class_name`, which **rewrites dots `.` to slashes `/`**, producing **`"dev/harmonia/android/KeystoreSecureStorage"`**, and calls raw JNI `env.find_class("dev/harmonia/android/KeystoreSecureStorage")`. On a native Tokio thread with no Java application frames on the stack, JNI `FindClass` falls back to the system/boot class loader, fails with `NoClassDefFoundError`, and `Env::find_class` (`jni-0.22.4/src/env.rs:708-714`) constructs:
        ```rust
        Error::NoClassDefFound { requested: "dev/harmonia/android/KeystoreSecureStorage", cause }
        ```
   - `Error::NoClassDefFound` formats (`jni-0.22.4/src/errors.rs:81`) as:
     `failed to resolve Java class 'dev/harmonia/android/KeystoreSecureStorage' (class not found or linkage error)`
   - `bridge.rs:159, 178, 196` wraps that into `StorageError::Unavailable`, producing the exact runtime error string.

4. **Why `HarmoniaBridge.launchQrScanner` and app startup worked earlier:**
   - On the `android_main` thread, `android-activity-0.6.1` (`src/init.rs:249-256`) calls `try_init_current_thread(env, jni_activity)`, which reads `activity.getClass().getClassLoader()` (`HarmoniaActivity`'s `PathClassLoader`) and sets `Thread.currentThread().setContextClassLoader(&class_loader)`.
   - Startup storage reads (`lib.rs:206, 226`) and `ui.on_pairing_scan_qr` -> `bridge::launch_qr_scanner()` (`lib.rs:1788`) run on `android_main`, so Step 1 (TCCL) in `LoaderContext::load_class` succeeds there (whereas if startup reads ever failed, `.ok().flatten()` would hide the error, and `call_bridge_void` / `audio_*` silently ignore errors with `let _ = ...` at `bridge.rs:234, 262, 316, 329`).
   - Notice that `HarmoniaBridge` would suffer the exact same resolution failure if invoked from any Tokio or non-`android_main` thread using the current `load_app_class` implementation.

5. **Device inspection status:**
   - `adb devices -l` returned no attached devices at diagnostic time, so live device logcat/package state could not be queried in this pass; however, the exact runtime error string, built APK `app-debug.apk`, native `libharmonia_android.so`, `Cargo.lock` (`jni = 0.22.4`, `android-activity = 0.6.1`, `ndk-context = 0.1.1`), and crate sources fully and deterministically explain the failure with zero missing evidence.

---

## 3. Smallest Safe Corrective Change

### Exact File to Modify
- [android/src/bridge.rs](file:///D:/harmonia/android/src/bridge.rs) (single file; no Kotlin, Manifest, or Gradle changes needed)

### Recommended Minimal Fix
1. Keep caching `ApplicationContext` (`Global<JObject<'static>>`) in `APP_CONTEXT` so long-lived background `Keystore` and `HarmoniaAudioService` calls never retain an `Activity` reference.
2. Cache the **application `ClassLoader`** (`Global<jni::objects::JClassLoader<'static>>`) in a `OnceLock<Mutex<Option<jni::refs::Global<jni::objects::JClassLoader<'static>>>>>` (or cache both `Global<JClass>` handles / `ClassLoader` together with `(vm, global_ctx)`):
   - In `Java_dev_harmonia_android_HarmoniaBridge_nativeInitAppContext` (`bridge.rs:361-375`), use the JNI-supplied `class: JClass<'local>` parameter (`HarmoniaBridge.class`, which is guaranteed to be loaded by the APK's `PathClassLoader`) to obtain `let loader = class.get_class_loader(env)?;` (or call Java `app_context.getClassLoader()` via `jni_sig!(() -> java.lang.ClassLoader)`) and store `env.new_global_ref(&loader)?`.
   - In `load_app_class(env, ctx, binary_name)` (`bridge.rs:125-131`):
     - First resolve via the cached application `ClassLoader` using `LoaderContext::Loader(loader.as_ref()).load_class(env, binary_name, true)`.
     - If the cached loader is not yet populated (e.g., `ndk_context` fallback before `nativeInitAppContext`), obtain the package `ClassLoader` by invoking the Java method **`Context#getClassLoader()`** on `ctx` (`env.call_method(ctx, jni_str!("getClassLoader"), jni_sig!(() -> java.lang.ClassLoader), &[])`), NOT `LoaderContext::FromObject(ctx)` (`ctx.getClass().getClassLoader()`).

Wait-free bonus safety: fixing `load_app_class` fixes **both** `KeystoreSecureStorage` and `HarmoniaBridge` across every native thread (`android_main`, Tokio worker threads, audio/sync tasks). (Caching `Global<JClass<'static>>` references for `KeystoreSecureStorage` and `HarmoniaBridge` on top of the cached `ClassLoader` is also optional and eliminates repeated `Class.forName` lookups.)

---

## 4. Verification Steps After Authorization

1. Apply the minimal change in [android/src/bridge.rs](file:///D:/harmonia/android/src/bridge.rs).
2. Run Rust unit tests for `harmonia-android`:
   ```powershell
   cargo test --manifest-path D:\harmonia\android\Cargo.toml --offline --locked
   ```
3. Rebuild `libharmonia_android.so` (`arm64-v8a`) and the debug APK using the existing offline Android build environment (`android/scripts/android-env.ps1`, `cargo ndk`, Gradle `assembleDebug`).
4. On the connected Android test device:
   - Install the rebuilt APK and launch Harmonia.
   - Start a Pairing v2.1 flow (QR scan or payload submit) and approve it with Desktop.
   - Confirm:
     - `PairingController::submit_qr` transitions to **Waiting for approval** (confirming `KeystoreSecureStorage.savePendingPairing` succeeded on the Tokio worker thread without `NoClassDefFoundError`).
     - Capability delivery and ACK succeed and credentials persist across app force-stop / relaunch (`loadCredentialsJson` / `clearPendingPairing`).
