# Harmonia Desktop — Liquid Glass Redesign Report

Date: 2026-11-30
Target crate: `desktop/` (`harmonia-desktop v0.1.0`, Slint 1.19.1)
Companion docs: `desktop/docs/LIQUID_GLASS_DESIGN_REPORT.md` (renderer findings), `desktop/docs/HARMONIA_DESIGN_SYSTEM.md` (prior design system)

---

## 1. Executive Summary

The desktop UI was re-skinned to a restrained Apple-inspired **Liquid Glass** look — neutral graphite surfaces, a single cyan accent (`#55C7F2`), translucent glass composites — without touching playback, queue, pairing, or networking logic. In the same pass, **Shuffle** and **Repeat** (Off → Track → Album) were added to the player bar, driven entirely by existing Rust-side queue state and persisted through the existing `preferences.json` (no DB migration).

`liquid-rust` integration was evaluated and is a **documented NO-GO** (Section 4): Slint 1.19.1 in this tree is compiled with the CPU FemtoVG renderer, exposes no wgpu device/queue, and cannot satisfy `liquid-rust` v0.2.6's API contract. The visual target is met with Slint-native approximations (translucent graphite fills, hairline borders, specular rims, Slint `backdrop-blur` on floating layers).

**Verification status (all executed this session):**

| Check | Result |
|---|---|
| `cargo fmt --all -- --check` | clean |
| `cargo test -p harmonia-desktop` | 34 passed, 0 failed, 1 ignored (pre-existing bench) |
| `cargo test -p harmonia-shared` | all pass (12) |
| `cargo check -p harmonia-desktop` | clean (1 pre-existing dead-code warning in `streaming.rs`) |
| Real Desktop launch (`--verify-screenshots`) | 17 snapshots rendered at 3 resolutions, clean exit |

Unverified items are listed honestly in Section 12.

---

## 2. Scope and Invariants

**Changed:**
- `desktop/ui/theme.slint` — full palette replaced with the required neutral-graphite + cyan system (Section 6).
- `desktop/ui/components/glass_player.slint` — Shuffle/Repeat controls.
- `desktop/ui/components/icons.slint` — new `IconShuffle`, `IconRepeat` vector `Path` icons (no new image assets).
- `desktop/ui/app.slint` — root props/callbacks pass-through for the two controls.
- `desktop/ui/strings.slint` + `desktop/src/i18n.rs` — 4 new labels (RU defaults + EN copy).
- `desktop/src/main.rs` — `RepeatMode`, queue-advance logic, prefs load/save hooks, UI sync, 8 new tests.
- `desktop/src/i18n.rs` — `load_playback_prefs` / `save_playback_prefs` helpers + 1 new test.

**Preserved (untouched on purpose):**
- Automatic next-track transition via the 250 ms repeating progress timer → `advance_queue`.
- Persistent audio sink reuse (`Arc<Mutex<Option<MixerDeviceSink>>>`), background decoder init on `spawn_blocking`, `playback_gen` stale-generation guards.
- Artwork/audio bounded file caches (`BoundedFileCache`) and fetch bounds.
- Lightweight UI sync: `sync_queue_model` only on state change; the progress timer does a cheap lock + read per tick and no work while paused/stopped.
- Queue model shape: Rust owns order; Slint renders `QueueItem { index, track_id, title, artist, duration_label, is_current }`.
- Server, auth, pairing, Tailscale, firewall, production config, DB, music — zero changes.
- No second UI framework, no new rendering dependencies, no SDK installs, no binary replacement.

---

## 3. Pre-Change Audit

Audited before any edit (no assumptions):

- **Build path:** `desktop/build.rs` compiles `ui/app.slint` via `slint-build 1.19.1`; binary `harmonia-desktop`.
- **Renderer features (from `Cargo.toml`/`Cargo.lock`, confirmed in prior report):** default Slint features `backend-winit`, `renderer-femtovg`, `renderer-software` — CPU rendering, **no wgpu anywhere in the tree**.
- **Playback state machine:** `SharedState` in `main.rs` holds `queue: Vec<Track>`, `queue_index`, `current_track`, `player: Option<rodio::Player>`, `playing/paused/can_seek`, plus pairing/library/cache fields. Queue order is never represented in Slint.
- **Advance path:** progress timer (250 ms, `main.rs:~1798`) checks `player.empty()` → `advance_queue` (manual `on_next_track` calls the same function). Old behavior: linear `cur + 1`, stop at end.
- **Enqueue paths:** `enqueue_and_maybe_play_tracks` (replaces queue on `play_immediately=true`, appends otherwise), `play_or_queue_album`, track play/queue — all converge on one function.
- **Prefs:** `HARMONIA_PREFS_PATH` or `%APPDATA%/Harmonia/preferences.json`; `i18n::update_prefs_json(path, closure)` creates the directory, reads the JSON map, mutates, writes pretty JSON — the existing extension point (already used for locale, recent tracks, server URL).
- **UI:** `GlassIconButton` in `glass_button.slint` already exposed an `active` state (accent-tinted ghost) — no new component needed for toggle affordances.
- **Prior design report** established: `backdrop-blur` works in Slint 1.19.1 FemtoVG (visually verified), alpha `#RRGGBBAA` supported, drop shadows work via `BoxShadowCache`, inner-shadow properties are Skia-only (avoided).

---

## 4. Renderer Findings & liquid-rust Decision

**Decision: NO-GO for `liquid-rust`.** Exact limitation:

1. **Slint 1.19.1 in this project uses the CPU FemtoVG renderer** (features `renderer-femtovg`/`renderer-software`). The dependency tree contains **no wgpu** and no Slint API that exposes a GPU `Device`/`Queue`/render target to application code.
2. **`liquid-rust` v0.2.6 is built on wgpu 30.0.2** and its contract is `Renderer::render(...)` receiving a wgpu device/queue/target plus a **backdrop texture** (the scene behind the glass to refract). Neither the device/queue nor a per-frame backdrop surface is obtainable from Slint's FemtoVG pipeline, so no `Material` (`regular`, `clear_bar`, `tinted`, …) can be constructed against it.
3. `Material::tinted(...)` for the primary playback action is therefore **N/A** (the requested fallback — document the limitation and use Slint approximations — is what this report implements).

**What was used instead:**

- Slint's native **`backdrop-blur`** (supported in 1.19.1, previously verified) on the floating overlay tiers only, per the design system's blur budget.
- **Composite translucent graphite fills** for glass tiers (e.g. `glass-player-bg: #0C1013ED`, `glass-modal-bg: #11171CF5`) — real alpha blending over whatever is behind, i.e. functional glass where the content actually moves under chrome.
- **Hairline borders + 1 px specular top rims** for the "liquid" edge light, since Slint 1.19 lacks inner-shadow on FemtoVG.
- Requirement mapping without liquid-rust:
  - `Material::regular()` (text controls) → **opaque graphite input surfaces** (`glass-input-bg: #0C1013`, `glass-input-focus-bg: #11171C`) — text controls get no glass, per the design rule.
  - `Material::clear_bar()` (media/dock surfaces) → **translucent bar composites** (`glass-player-bg`, `glass-header-bg`, `glass-floating-bg`).
  - `Material::tinted(...)` (primary action) → **accent-fill primary** (`accent-primary #55C7F2` with `#071018` on-accent text) — documented deviation.

---

## 5. Architecture-Based Implementation Plan

The change composes of four decoupled layers, each verified independently:

1. **State layer (`main.rs`):** queue order, `queue_index`, `shuffle: bool`, `repeat_mode: RepeatMode`, `repeat_album_id: Option<String>`, `shuffle_remaining: Vec<usize>` — all inside the existing `SharedState` under the existing mutex. No new actors, no new threads, no DB.
2. **Decision layer (`main.rs`):** one pure function `next_playback_index(&mut SharedState) -> Option<usize>` replaces the inline `cur + 1` logic in `advance_queue`. It is the single choke point for auto-advance and manual "next", so both behave identically. It mutates only `repeat_album_id` and `shuffle_remaining` — never the queue vector itself (no library mutation, no reindexing of `QueueItem`s).
3. **UI layer (Slint):** `GlassPlayer` gains two `in` props (`shuffle-enabled: bool`, `repeat-mode: string`) and two callbacks (`shuffle-toggled()`, `repeat-toggled()`); `app.slint` mirrors them at root. Buttons reuse the existing `GlassIconButton` `active` state; icons are inline `Path`s. Zero new components, zero new assets.
4. **Persistence layer (`i18n.rs`):** `load_playback_prefs` / `save_playback_prefs` built on the existing `update_prefs_json`; keys `shuffle: bool`, `repeat_mode: "off"|"track"|"album"`. Loaded at startup, applied to the UI before first frame; saved on every toggle. No migration — absent keys default to off.

**State machines**

Shuffle (pool-based):
- `shuffle_remaining` holds unplayed queue indices for the current cycle. Rebuilt only when empty, from all indices `≠ current` and in-scope, ordered by a **deterministic splitmix64 Fisher-Yates** seeded with the current track ID (no new RNG dependency). Popped one per advance → **no immediate duplicates, no repeats until the cycle is exhausted**.
- Pool cleared on: shuffle toggle, repeat-mode change, queue replace/append, remove, clear, and manual selection (selected index is retained out of the pool via `retain(|&i| i != cur)`).
- Degenerate cases: empty queue → `None`; single-track queue or single-track album scope → replay current instead of stopping.

Repeat:
- Button cycles `Off → Track → Album → Off` (verified in `on_repeat_toggled`).
- **Track:** always returns current index.
- **Album:** scope = current track's `album_id`; `repeat_album_id` is re-anchored whenever the current track's album differs (so manual track or album selection re-anchors automatically — including `on_play_album`, which replaces the queue via the shared enqueue path). Next = first in-scope index after current; at queue end, wrap to the first in-scope index scanning `0..=cur`; if none, replay current.
- `RepeatMode` derives `Debug` (needed by `assert_eq!` in tests) and is serialized as a lowercase string.

---

## 6. Design System: Liquid Glass in Slint

Palette centralized in `desktop/ui/theme.slint` (`HarmoniaTheme`); **hardcoded 8-digit hex colors occur only in this file**.

| Token | Value | Role |
|---|---|---|
| `bg-main` | `#080A0C` | Main background |
| `bg-sidebar` / `bg-topbar` | `#0C1013` | Secondary surfaces |
| `bg-stage` / `surface-card` | `#11171C` | Glass stage / cards |
| `surface-elevated` | `#171F25` | Elevated glass |
| `surface-hover` | `#202B33` | Hover |
| `border-standard` | `#293640` | Hairline border |
| `text-primary` / `secondary` / `muted` | `#F2F6F8` / `#9AA8B3` / `#697984` | Text hierarchy |
| `accent-primary` / `bright` / `deep` | `#55C7F2` / `#78D5F7` / `#32AADB` | Sole interactive accent |

Glass composites: `glass-player-bg #0C1013ED`, `glass-header-bg #0C1013E3`, `glass-floating-bg #11171CEE`, `glass-modal-bg #11171CF5`, `glass-card-bg #11171CEB`, `glass-scrim #040508D6`. Specular rims: 1 px `#FFFFFF12` inner rectangles inside `clip: true` containers. Accent tints for active states: `accent-subtle-bg #55C7F218`, `accent-hover-bg #55C7F22B`, `accent-border #55C7F280`.

Controls: `GlassIconButton` (ghost + `active` accent state + `primary` variant), `IconShuffle`/`IconRepeat` vector paths; active icon color `accent-bright`, idle `text-secondary`, hover `accent-hover`. Player bar uses the `clear_bar`-equivalent composite (`glass-player-bg`) — no blur on the bar itself (static content behind it), blur reserved for modal/floating tiers only.

---

## 7. Shuffle

- Toggle: `on_shuffle_toggled` flips `s.shuffle`, clears `shuffle_remaining`, persists `shuffle`, pushes `set_shuffle_enabled` to the UI.
- Selection: pool rebuild (Section 5) happens inside `next_playback_index`, so auto-advance and manual "next" share identical behavior.
- Guarantees (unit-tested): no immediate duplicate; no index repeated before the pool is exhausted; current index never in the rebuilt pool; empty/one-track safe; no queue/library mutation (only `shuffle_remaining` and `queue_index` change).
- Manual selection while shuffle is on: `on_play_track` / `on_play_queue_index` remove the chosen index from the pool (`retain`), so the just-selected track cannot be re-drawn immediately.

## 8. Repeat Mode

- Cycle `Off → Track → Album → Off`; label pushed to UI as `"off"|"track"|"album"` (EN/RU: "Repeat off / Repeat track / Repeat album", "Повтор выключен / трек / альбома").
- Repeat Track: re-plays the current track on every end-of-track event (including manual next).
- Repeat Album: wraps within the anchored album only; out-of-scope tracks are skipped forward and at the wrap boundary. Scope re-anchors on any manual track or album selection while the mode is active (verified by `repeat_album_reanchors_on_manual_selection`).
- Mode change clears the shuffle pool (`shuffle_remaining.clear()`), preventing stale pool indices across mode switches.

## 9. Persistence

- File: existing `preferences.json` (`HARMONIA_PREFS_PATH` override honored); written by `i18n::save_playback_prefs` through `update_prefs_json` (dir created, JSON map merged, pretty-written).
- Keys: `shuffle` (bool), `repeat_mode` (`"off"|"track"|"album"`). Missing/corrupt file → `(false, Off)`, no crash path.
- Other keys (locale, recent tracks, server URL…) are untouched — covered by the `playback_prefs_roundtrip_preserves_other_keys` test.
- No DB migration; no new storage format.

## 10. Performance & 60 FPS Strategy

- **No new per-frame work introduced.** The only recurring timer is the existing 250 ms progress timer, which early-returns (lock + two bool reads) when paused/stopped/dragging; while playing it does one `get_pos()` read and two `set_*` calls.
- **Queue sync is event-driven** (`sync_queue_model` on enqueue/remove/advance), not per-frame; `QueueItem` list rebuilds only when the queue actually changes.
- **GPU resource reuse:** Slint scene graph objects are reused; artwork is a cached `Image` handle (bounded `BoundedFileCache`), decoder stays on `spawn_blocking`, sink is persistent. No full-window redraws, no large per-frame textures, no whole-window blur (blur is static on floating tiers; player bar uses a flat translucent composite).
- **Idle behavior:** no idle animation loops exist in the player bar; all Slint animations are short property transitions (140–220 ms) that finish and stop consuming frames.
- **Reduced transparency/motion:** *not implemented* — Slint 1.19 has no exposed reduced-motion/reduced-transparency query and no OS hook was added. Static glass is used where possible (no animated glass), which mitigates but does not satisfy the requirement; see Section 12.

## 11. Tests & Verification Results

**New tests (all passing):**

`main.rs::shuffle_repeat_tests` (8):
1. `empty_and_single_track_queues_are_safe` — empty queue → stop; 1-track queue safe under Off and Album.
2. `shuffle_has_no_immediate_duplicates_until_cycle_exhausted` — 5-track pool, 4 advances: no adjacent or early repeats.
3. `shuffle_pool_never_rebuilds_with_current_index_inside` — manual selection removes the index from the pool.
4. `repeat_off_advances_and_stops_at_end` — linear advance, `None` at end.
5. `repeat_track_replays_current` — from any index.
6. `repeat_album_wraps_within_album_scope` — queue `A1 A2 B1 A3`: skips B1, wraps `A3 → A1`, scope = A.
7. `repeat_album_reanchors_on_manual_selection` — manual pick of B1 re-anchors scope to B; single-track B wraps to itself.
8. `shuffle_with_repeat_album_stays_in_scope` — 8 advances, every pick in the anchored album, no immediate duplicates.

`i18n::tests` (1):
9. `playback_prefs_roundtrip_preserves_other_keys` — save/load round-trip for all three modes, locale key preserved.

**Command results (executed this session):**

| Command | Outcome |
|---|---|
| `cargo fmt --all -- --check` | clean (no diff) |
| `cargo test -p harmonia-desktop` | `34 passed; 0 failed; 1 ignored` (the ignored test is the pre-existing benchmark) |
| `cargo test -p harmonia-shared` | all tests pass (12) |
| `cargo check -p harmonia-desktop` | clean; single pre-existing warning: `remove_key` dead code in `streaming.rs` (not introduced here) |
| `cargo build -p harmonia-desktop` | success (dev profile, 46 s on warm cache) |
| Real Desktop launch: `harmonia-desktop.exe --verify-screenshots <temp>` | launched, rendered **17 snapshots** at 1366×768, 1600×900, 1280×720 (home, grids, details, tracks+playback, context menu, queue drawer, search, devices/QR, settings, compact layouts, error state, connect dialog), clean exit |

Server probe during launch: `http://100.78.60.25:8083/health` answers (401 without token) — network path alive; no loopback server present. The launch above therefore exercised the offline/unauthenticated UI path, not authenticated playback.

## 12. Limitations, Unverified Items, Next Steps

**Honest status — verified vs not:**

- ✅ Verified: compilation, fmt, unit tests (9 new, all green), real window launch + snapshot capture at 3 resolutions, prefs round-trip, queue/shuffle/repeat state machines.
- ⚠️ **Not visually verified:** snapshot pixel review — this environment cannot read images, so the 17 PNGs in `%TEMP%\harmonia_verify_lg\` have not been eyeballed. Open them to confirm the glass look, icon rendering, and shuffle/repeat button states.
- ⚠️ **Not verified live:** authenticated connection, real audio playback through shuffle/repeat transitions, and 60 FPS under GPU load (no profiling harness run). The 250 ms timer cadence means progress UI updates at ~4 Hz by design; "60 FPS" applies to interaction/animation, which was not benchmarked.
- ⚠️ **Not implemented:** reduced-transparency / reduced-motion OS settings (Section 10). If required, add a DWM/registry check at startup to swap glass composites for opaque equivalents and disable transitions.
- ⚠️ **Edge documented:** Repeat Album with an album whose tracks all lie before the current index at wrap time falls back to replaying the current track (by design, prevents stalls).
- ⚠️ **Design deviation:** no liquid-rust, no `Material::*` (Section 4); accent play button uses a flat accent fill instead of `tinted` refraction.
- ⚠️ All changes are **uncommitted** (working tree only).

**Suggested next steps (not done, by scope):**
1. Visual QA pass over the 17 snapshots; adjust glass tier alphas if the bar reads too opaque/too light.
2. One authenticated live session: toggle shuffle mid-play, switch repeat modes, stop/start, restart app, confirm persistence survives.
3. Optional: reduced-motion support (DWM `AnimationsEnabled` + transparency registry check).
4. Commit when approved.
