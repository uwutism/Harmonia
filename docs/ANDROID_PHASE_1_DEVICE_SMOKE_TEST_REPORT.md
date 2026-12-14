# Harmonia — Android Phase 1 Device Smoke Test Report

**Date:** 2026-11-26  
**Project Root:** `D:\harmonia`  
**Overall Phase 1 Result:** **PASS** *(Runtime startup, native library load, Slint renderer, and foreground task verified; UI visual verification and live `HarmoniaAudioService` playback remain pending manual screen inspection and Phase 2)*

> Per safety constraints, the APK was **not** reinstalled or updated, app data was **not** cleared, the persistent ADB daemon was **not** restarted, the whole device log buffer was **not** cleared, and no pairing or authenticated API calls were initiated.

---

## 1. Check Matrix (`PASS` / `FAIL` / `BLOCKED`)

| # | Check | Status | Verified Summary |
|---|---|---|---|
| 1 | **ADB Connection & Authorization** | **PASS** | `3B15AV01LE500000` (`device`, `transport_id:1`), persistent ADB server used throughout without restarts. |
| 2 | **Device & Environment Inspection** | **PASS** | OnePlus `PJZ110` (`OP5D0DL1`), Android `17` (`SDK 37`), `arm64-v8a` only, `316G` free on `/data/user/0`. |
| 3 | **Installed Package & Version Verification** | **PASS** | `dev.harmonia.android` (`versionCode=1`, `versionName=0.1.0`, `primaryCpuAbi=arm64-v8a`, installed `2026-11-26 13:48:27`), cert fingerprint matches freshly built `app-debug.apk`. |
| 4 | **Activity Launch (`am start`)** | **PASS** | `am start -n dev.harmonia.android/.HarmoniaActivity` brought existing task `t6897` cleanly to the front; `ResumedActivity` is `dev.harmonia.android/.HarmoniaActivity`. |
| 5 | **Process & Foreground Stability** | **PASS** | PID `19833` remains alive (`curProcState=2`, `FOREGROUND_APP_ADJ`, `TOTAL PSS=98230 KB`), `mFocusedApp` stays `.HarmoniaActivity`, zero ANRs. |
| 6 | **Native Rust Library (`libharmonia_android.so`)** | **PASS** | `android_main`, 4x `tokio-rt-worker`, `stdio-to-logcat`, and `14112 KB` native heap active in PID `19833`; zero crashes in `logcat -b crash` after `06:20`. |
| 7 | **Slint Initialization & Frame Surface** | **PASS** | `slint vsync` thread active, `libEGL` GLES bound, `BLASTBufferQueue` dequeuing `1440x3168` frames, WindowManager `HAS_DRAWN`, `EGL+GL mtrack=23820 KB`. |
| 8 | **Audio Foreground Service (`HarmoniaAudioService`) Prerequisites** | **PASS** | `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_MEDIA_PLAYBACK`, `WAKE_LOCK`, and `POST_NOTIFICATIONS` all `granted=true`; `<service android:foregroundServiceType="mediaPlayback">` declared cleanly. |
| 9 | **Audio Foreground Service Live Start / Playback** | **BLOCKED** | Currently idle (`ExecutingServices: 0`) because `HarmoniaAudioService` starts only on `ACTION_PLAY`; audio playback requires authenticated pairing (deferred past Phase 1 stop boundary). |
| 10 | **Visual Screen Rendering / Theme / Localization** | **BLOCKED (Manual User Check)** | System locale is `[ru_RU]`, night mode, cutout/bar bounds `Rect(0, 160 - 1440, 3104)`; actual pixel rendering and dark graphite / sky blue UI appearance must be confirmed on the physical phone screen. |

---

## 2. Device & Android Environment

Captured read-only via `%LOCALAPPDATA%\Android\Sdk\platform-tools\adb.exe`:

| Property | Value |
|---|---|
| **ADB Serial / State** | `3B15AV01LE500000` (`device`, `product:PJZ110`, `model:PJZ110`, `device:OP5D0DL1`) |
| **Manufacturer / Model** | `OnePlus` `PJZ110` |
| **Android Release / API Level** | Android `17` (`ro.build.version.sdk = 37`) |
| **CPU ABI / ABI List** | `arm64-v8a` (`ro.product.cpu.abilist = arm64-v8a` — 64-bit-only device) |
| **Locale & Display Config** | `[ru_RU]`, `sw360dp`, `w360dp h736dp`, `640dpi`, `1440x3168` (`mAppBounds=Rect(0, 160 - 1440, 3104)`), `night` |
| **Storage (`/data/user/0`)** | `/dev/block/dm-38`: `458G` total, `142G` used, `316G` available (`32%` used) |
| **Standby Bucket** | `10` (`ACTIVE`) |

---

## 3. Installed APK / Package Verification

Inspected via `adb shell pm path dev.harmonia.android` and `adb shell dumpsys package dev.harmonia.android`:

| Field | Device Value | Match Against Local Build |
|---|---|---|
| **Package Name** | `dev.harmonia.android` (`appId=10440`) | Exact match |
| **APK Path** | `/data/app/~~bpnJ66FHnRDdzOCKzP5C6A==/dev.harmonia.android-TmfS52FZqSH7Ffp_oNaIow==/base.apk` | Installed cleanly |
| **Version** | `versionCode=1`, `versionName=0.1.0` | Exact match |
| **SDK Levels** | `minSdk=26`, `targetSdk=34` | Exact match |
| **Native ABI** | `primaryCpuAbi=arm64-v8a`, `extractNativeLibs=false` | Matches fresh `arm64-v8a` build |
| **Signing Certificate (v2)** | `0E69FD9B8F0DFCE5C912D5C0C9664650AE7EF6B0E79D7F8B5AD436A251732E08` (`SHA256withRSA`) | Matches `apksigner verify` on `app-debug.apk` |
| **Install Timestamp** | `firstInstallTime=2026-11-26 13:48:27`, `lastUpdateTime=2026-11-26 13:48:27` | Current install |
| **Installer / Origin** | `com.android.packageinstaller` (origin `org.telegram.messenger`) | Manual install confirmed |
| **Launchable Activity** | `dev.harmonia.android/.HarmoniaActivity` (`android.intent.action.MAIN` / `LAUNCHER`) | Exact match |
| **Granted Install Permissions** | `INTERNET`, `ACCESS_NETWORK_STATE`, `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_MEDIA_PLAYBACK`, `WAKE_LOCK` (`granted=true`) | Exact match |
| **Granted Runtime Permissions** | `POST_NOTIFICATIONS` (`granted=true`), Android 17 `ACCESS_LOCAL_NETWORK` (`granted=true`); `CAMERA` (`granted=false` until QR scan requested) | Ready for UI/FGS; camera prompts on scan |

---

## 4. Activity Launch, Process & Runtime Status

### Launch Command
```powershell
adb shell am start -n dev.harmonia.android/.HarmoniaActivity
```
**Output:**
```text
Starting: Intent { cmp=dev.harmonia.android/.HarmoniaActivity }
Warning: Activity not started, its current task has been brought to the front
```
PID `19833` had already been started cleanly after the `13:48:27` installation and resumed immediately into Task `#6897`.

### Process & Window Diagnostics (`13:53:44` – `13:54:57`)
- **Process state (`dumpsys activity processes dev.harmonia.android`):**
  - `ProcessRecord{ebcdda1 19833:dev.harmonia.android/u0a440}`
  - `curProcState=2 mRepProcState=2 setProcState=2` (`PROCESS_STATE_TOP`), `FOREGROUND_APP_ADJ`, `foregroundActivities=true (rep=true)`.
- **Activity & Window focus (`dumpsys activity activities` / `dumpsys window`):**
  - `topResumedActivity=ActivityRecord{128835612 u0 dev.harmonia.android/.HarmoniaActivity t6897}`
  - `ResumedActivity: ActivityRecord{128835612 u0 dev.harmonia.android/.HarmoniaActivity t6897}`
  - Immediately after `am start` (`13:53:44`–`13:54:10`), `mCurrentFocus=Window{f65077a u0 dev.harmonia.android/dev.harmonia.android.HarmoniaActivity}` and `mFocusedApp=ActivityRecord{128835612 ...}`. *(A subsequent `13:54:55` check saw `NotificationShade` temporarily take `mCurrentFocus` while `ResumedActivity` and `mFocusedApp` remained `.HarmoniaActivity`.)*
- **Memory & Graphics (`dumpsys meminfo dev.harmonia.android`):**
  - `TOTAL PSS: 98230 KB` (`TOTAL RSS: 234116 KB`)
  - `Native Heap: 14112 KB`, `EGL mtrack: 18316 KB`, `GL mtrack: 5504 KB`, `Gfx dev: 908 KB`, `Code: 25272 KB`
  - `Views: 6`, `ViewRootImpl: 1`, `Activities: 1`

---

## 5. Native Library, Slint & Audio Service Findings

### Native Rust Library & Slint Initialization
`adb shell ps -A -T -p 19833` confirmed all expected native runtime threads alive inside PID `19833`:
- `android_main` (`TID 19868`): `android-activity` / Slint main native event loop alive.
- `tokio-rt-worker` × 4 (`TIDs 19872–19875`): Harmonia Rust Tokio async worker pool alive.
- `slint vsync` (`TID 19876`): Slint OpenGL ES vsync driver thread alive.
- `stdio-to-logcat` (`TID 19867`), `RenderThread` (`TID 19858`), `hwuiTask0`/`hwuiTask1`.

Logcat confirmed EGL/BLAST rendering (`1440x3168`) cleanly reaching `HAS_DRAWN` and GPU composition (`GpuWorkReport: 10440:dev.harmonia.android:26.4%`).

> **Note on Cold-Start Ring Buffer:** Because PID `19833` originally started shortly after installation (`~13:48`–`13:49`), its earliest `dlopen` boot lines had rotated out of the `main`/`system` ring buffer before `13:53` (and force-stop/log-clear was avoided per rules). However, the active `android_main` / `tokio-rt-worker` / `slint vsync` threads, `14112 KB` native heap, `23820 KB` EGL+GL allocation, and zero crashes confirm successful native load and Slint startup.

### Audio Foreground Service (`HarmoniaAudioService`)
- `dumpsys activity services dev.harmonia.android` currently returns `(nothing)` (`ExecutingServices: 0`), which is expected before playback is started.
- Static + device permission prerequisites are confirmed: [AndroidManifest.xml](file:///d:/harmonia/android/app/src/main/AndroidManifest.xml) declares `HarmoniaAudioService` (`exported="false"`, `foregroundServiceType="mediaPlayback"`), `FOREGROUND_SERVICE` / `FOREGROUND_SERVICE_MEDIA_PLAYBACK` / `POST_NOTIFICATIONS` / `WAKE_LOCK` are `granted=true`, and [HarmoniaAudioService.kt](file:///d:/harmonia/android/app/src/main/java/dev/harmonia/android/HarmoniaAudioService.kt) invokes `startForeground(NOTIF_ID, buildNotification(true))` immediately inside `onStartCommand(ACTION_PLAY)`.
- **Live FGS execution remains untested in Phase 1** (requires triggering audio playback after pairing).

---

## 6. Relevant Redacted Log Excerpts

### Startup / Resume & GL Surface Activity (PID `19833` — Zero App Errors)
```text
11-26 13:53:44.235 19833 19848 D VRI[HarmoniaActivity]: dispatchAppVisibility visible:true mUpcomingWindowFocus:false
11-26 13:53:44.252 19833 19833 D VRI[HarmoniaActivity]: relayoutWindow result, sizeChanged:false, surfaceControlChanged:true, ..., mWidth:1440, mHeight:3168, isSurfaceValid:true
11-26 13:53:44.253 19833 19833 I Surface : Creating surface for consumer VRI[HarmoniaActivity]#1(BLAST Consumer)1 with slotExpansion=1 for 64 slots
11-26 13:53:44.256 19833 19868 D libEGL  : set game api gles successfully
11-26 13:53:44.256 19833 19868 D BufferQueueProducer: [VRI[HarmoniaActivity]#1(BLAST Consumer)1](id:4d7900000001,api:1,p:19833,c:19833) connect: api=1 producerControlledByApp=true
11-26 13:53:44.256  2895  3347 I WindowManager: Window{f65077a u0 dev.harmonia.android/dev.harmonia.android.HarmoniaActivity} state from READY_TO_SHOW to HAS_DRAWN; reason: performShowLocked
11-26 13:53:44.281 19833 19833 D VRI[HarmoniaActivity]: onFocusEvent true
11-26 13:53:44.318 19833 19868 D BLASTBufferQueue: [VRI[HarmoniaActivity]#1](f:0,a:1) acquireNextBufferLocked size=1440x3168 mFrameNumber=1 applyTransaction=true
11-26 13:53:45.283 19833 19852 D OplusScrollToTopManager: dev.harmonia.android/dev.harmonia.android.HarmoniaActivity,This com.android.internal.policy.DecorView{...}[HarmoniaActivity] change focus to true
11-26 13:53:54.735  2145  2228 I GpuWorkeBPF: [GpuWorkReport] 10s | system:41.7% | 10230:com.android.systemui:31.8% | 10440:dev.harmonia.android:26.4%
```

### Crash Buffer Check (`adb logcat -d -b crash`)
- **Zero crashes after `06:20` on `11-26`** (including the `13:48:27` install and all `13:48`–`13:54` runtime execution).
- Earlier entries in the persistent `crash` ring buffer (`06:16:29`–`06:17:10`, PIDs `10148`–`12410`, path `dev.harmonia.android-5MsHmdH4yZMapf6TwrAaBg==`) were from the **pre-fix morning build** missing `_ZNSt6__ndk113__hash_memoryEPKvm`, which has since been resolved by the `android/build.rs` NDK r26 shim in the `13:48:27` build (`-TmfS52FZqSH7Ffp_oNaIow==`):
```text
11-26 06:17:10.818 12410 12410 E AndroidRuntime: java.lang.UnsatisfiedLinkError: Unable to load native library "/data/app/~~MYel-DqTxiRsBi4T0-AyXg==/dev.harmonia.android-5MsHmdH4yZMapf6TwrAaBg==/base.apk!/lib/arm64-v8a/libharmonia_android.so": dlopen failed: cannot locate symbol "_ZNSt6__ndk113__hash_memoryEPKvm" ...
```
- Minor `pid 2895` (`system_server`) OEM log lines during `am start` (`QosSceneRecognizer`, `OplusThermalStats`, `QuickStartUtils` with `callingPackage=com.android.shell`) reflect shell-initiated resume bookkeeping and had no impact on `dev.harmonia.android`.

---

## 7. Reproducible Errors & Findings

- **Reproducible errors in current (`13:48:27`) build during Phase 1:** **None observed.**
- **Historical `06:16`–`06:17` crash buffer entries:** Caused by an earlier pre-fix APK lacking the `android/build.rs` `__hash_memory` NDK r26 shim; already eliminated in the installed `13:48:27` APK.
- **OEM background note (`OplusHansManager`):** ColorOS freezer (`uid=10440`) froze/unfroze PID `19833` cleanly while backgrounded (`13:50`–`13:53`) without killing the process; long-running background audio playback (Phase 2) must verify that active `FOREGROUND_SERVICE_MEDIA_PLAYBACK` prevents freezer throttling while playing with screen off.

---

## 8. Exact Next Step Required

1. **Manual On-Screen Inspection (User):** Look at Harmonia currently open on the `PJZ110` screen and confirm:
   - Main UI renders cleanly without black/blank screen, clipping, or overlap under the top camera cutout / bottom navigation bar.
   - Darker graphite background and bright sky-blue accent palette appear cleanly, and Russian (`[ru_RU]`) text labels display properly.
   - Unpaired initial state / Setup prompt and tabs respond to touch navigation.
2. **Proceed When Authorized (Phase 2 — Live Connection & Pairing v2.1):** Once visual UI check is confirmed and user explicitly authorizes live Tailscale/Desktop pairing tests against `http://100.78.60.25:8083`, test:
   - TLS scheme rejection (`https://` negative test) & Settings UI without saving real secrets in chat.
   - Pairing v2.1 QR scan (`CAMERA` runtime permission prompt) -> Desktop Approve -> manual 64-hex capability delivery -> ACK -> library load, playback, HTTP Range seeking, lock-screen `HarmoniaAudioService` controls, and WebSocket sync.
