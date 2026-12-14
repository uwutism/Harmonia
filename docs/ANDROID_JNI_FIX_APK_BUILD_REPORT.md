# Harmonia Android JNI ClassLoader Fix — APK Build & Verification Report

## 1. Build Summary

All three requested steps completed cleanly with zero source or configuration edits, no device installation, and no server or pairing interactions.

| Step | Action | Working Directory | Result | Exit Code |
|---|---|---|---|---|
| 1 | Rebuild ARM64 native library (`cargo ndk -t arm64-v8a build --lib --features android-app --offline --locked`) | `D:\harmonia\android` | **PASS** (`2m 18s`) | `0` |
| 2 | Build Debug APK (`gradle.bat --offline :app:assembleDebug`) | `D:\harmonia\android` | **PASS** (`46s`, `37 actionable tasks: 5 executed, 32 up-to-date`) | `0` |
| 3 | Verify APK existence, signature, package metadata, `libharmonia_android.so` contents, size, timestamp, and SHA-256 | `D:\harmonia` | **PASS** | `0` |

---

## 2. Exact Build Commands & Outcomes

### Step 1 — Rebuild ARM64 Native Rust Library
```powershell
.\scripts\android-env.ps1 cargo ndk -t arm64-v8a build --lib --features android-app --offline --locked
```
- **Exit code:** `0` (`STEP1_EXIT=0`)
- **Output summary:** `Building arm64-v8a (aarch64-linux-android)` -> compiled `harmonia-shared v0.1.0`, `harmonia-android v0.1.0` -> `Finished 'dev' profile [unoptimized + debuginfo] target(s) in 2m 18s`.
- **Unstripped output:** `D:\harmonia\android\target\aarch64-linux-android\debug\libharmonia_android.so` (`376,078,760` bytes, modified `2026-11-26 16:14:42`).

### Step 2 — Build Android Debug APK
```powershell
.\scripts\android-env.ps1 cmd /c "C:\Users\alex-\tools\gradle-8.9\bin\gradle.bat --offline :app:assembleDebug"
```
- **Exit code:** `0` (`STEP2_EXIT=0`)
- **Key Gradle tasks executed:** `:app:cargoNdkDebug` (copied `arm64-v8a` library into `D:\harmonia\android\app\src\main\jniLibs`), `:app:mergeDebugJniLibFolders`, `:app:mergeDebugNativeLibs`, `:app:stripDebugDebugSymbols`, `:app:packageDebug`, `:app:assembleDebug`.
- **Result:** `BUILD SUCCESSFUL in 46s`.

---

## 3. APK Artifact Verification Details

### 3.1 File Metadata & Integrity
- **APK path:** `D:\harmonia\android\app\build\outputs\apk\debug\app-debug.apk`
- **Exists:** Yes
- **Size:** `137,760,199` bytes
- **Modification timestamp:** `2026-11-26 16:16:16`
- **SHA-256:** `85A1DE38CCADD164D97ED0D03434C80462938CE825A809628A75B27AF14F6650`

### 3.2 Signature Verification (`apksigner`)
Command executed:
```powershell
C:\Users\alex-\AppData\Local\Android\Sdk\build-tools\34.0.0\apksigner.bat verify --verbose --print-certs "D:\harmonia\android\app\build\outputs\apk\debug\app-debug.apk"
```
- **Exit code:** `0` (`APKSIGNER_EXIT=0`)
- **Result:** `Verifies`
- **Schemes:** APK Signature Scheme v2: `true` (v1: `false`, v3: `false`, v3.1: `false`, v4: `false`)
- **Signer #1 certificate DN:** `C=US, O=Android, CN=Android Debug`
- **Signer #1 cert SHA-256:** `0e69fd9b8f0dfce5c912d5c0c9664650ae7ef6b0e79d7f8b5ad436a251732e08` (`RSA` `2048` bits)

### 3.3 Package Name, Version, SDK, and Supported Architectures (`aapt2 dump badging`)
- **Package name:** `dev.harmonia.android`
- **Version:** `versionCode='1'`, `versionName='0.1.0'`
- **SDK levels:** `sdkVersion:'26'` (`minSdk`), `targetSdkVersion:'34'`, `compileSdkVersion:'34'` (`platformBuildVersionName='14'`)
- **Native architectures declared (`native-code`):** `'arm64-v8a'`, `'x86_64'`
- **APK `lib/` entries:**
  - `lib/arm64-v8a/libharmonia_android.so` (`50,975,880` bytes stripped)
  - `lib/x86_64/libharmonia_android.so` (`28,871,512` bytes stripped — from pre-existing `app/src/main/jniLibs/x86_64/libharmonia_android.so` last modified `2026-11-26 06:30:18`; only `arm64-v8a` was rebuilt in this run)

### 3.4 Verification of Packaged ARM64 `libharmonia_android.so`
- **Staged unstripped `.so` (`app/src/main/jniLibs/arm64-v8a/libharmonia_android.so`):**
  - Size: `376,078,760` bytes
  - Modified: `2026-11-26 16:14:42`
  - SHA-256: `BF8909A6EACE28B347EC117836ADE7C068835A8B910F018287D542B45EAF5010`
- **Packaged stripped `lib/arm64-v8a/libharmonia_android.so` extracted from `app-debug.apk`:**
  - Size: `50,975,880` bytes
  - SHA-256: `E40F997198E8E2BCB8BB7F981996C7881E832A9B243715F839E993C709996C55` (matches Gradle `stripDebugDebugSymbols` output `app\build\intermediates\stripped_native_libs\debug\stripDebugDebugSymbols\out\lib\arm64-v8a\libharmonia_android.so` byte-for-byte)
- **Dynamic symbol verification (`llvm-nm -D`):**
  - `0000000001382c58 T Java_dev_harmonia_android_HarmoniaBridge_nativeInitAppContext`
  - `00000000017a3468 T android_main`
- **Updated JNI `ClassLoader` fix string markers present inside APK's `lib/arm64-v8a/libharmonia_android.so` (`llvm-strings`):**
  - `()Ljava/lang/ClassLoader;`
  - `(Ljava/lang/String;ZLjava/lang/ClassLoader;)Ljava/lang/Class;`
  - `HarmoniaBridge.nativeInitAppContext failed to cache ClassLoader: `
  - `HarmoniaBridge.nativeInitAppContext panicked while caching ClassLoader`
  - `HarmoniaBridge ClassLoader is null`
  - `HarmoniaBridge class reference is null`
  - `Context.getClassLoader() returned null and app ClassLoader is not cached`
  - `Application context is null and app ClassLoader is not cached`

---

## 4. Boundary Confirmation

- No source files or configuration files were modified.
- No APK was installed on any device.
- No production server connection, pairing operation, token/credential access, database update, firewall change, or Tailscale change was performed.
