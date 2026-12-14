# Harmonia Desktop — Mandatory Design Quality Gate (8-Step Rule)

Applies to **every** future UI implementation, refactor, or redesign inside `D:\harmonia\desktop\`.  
No UI pull request, visual iteration, or `.slint` / UI-state change is complete until all 8 steps are executed and documented truthfully.

---

## Step 1 — Inspect Real Tokens & Components First (No Hallucinated Vocabulary)

- Read `D:\harmonia\desktop\ui\theme.slint` (`HarmoniaTheme`), `types.slint`, `components/*.slint`, `views/*.slint`, and `desktop/src/main.rs` UI state bindings before writing code.
- Cross-check against [HARMONIA_DESIGN_SYSTEM.md](file:///d:/harmonia/desktop/docs/HARMONIA_DESIGN_SYSTEM.md).
- Never invent ungrounded spacing values, ad-hoc hex colors, or implicit tokens inside `.slint` files. Every new visual token must be justified and added directly to `HarmoniaTheme`.

---

## Step 2 — State Aesthetic Direction & Spotify-Inspired IA Rationale

Before modifying components or screens, explicitly write down:
- Target view/component role in the **Spotify-Inspired Liquid Glass × Graphite × Soft Blue** IA (Left Rail / Unified Top Bar / Content Stage / Right Queue / Compact Bottom Player / Modal).
- How the change preserves calm graphite dominance (`#0B0D10`–`#242D36`), restricts accent to **Soft Blue (`#78BFE8` family) ONLY**, bans all green and neon cyan, and avoids cloning Spotify pixel-for-pixel.

---

## Step 3 — Diagnose the Top 3 Concrete Problems in Existing UI Screenshots

Never design blindly. Visually inspect current baseline screenshots (`desktop/docs/screenshots/v2_*.png` or latest verification captures) and explicitly name the **top 3 concrete visual, structural, or usability problems** being fixed (with component/file evidence, e.g., green status badges, doubled TopBar + Page Title headers, nested card-in-card borders, wasted empty space, clipped strings).

---

## Step 4 — List Exact Concrete Changes & Owned Files

Enumerate the specific files (`theme.slint`, `components/*.slint`, `views/*.slint`, `app.slint`, `src/i18n.rs`, `src/main.rs`), state changes, and interactions being added or removed. Verify complete state coverage (`empty`, `loading`, `partial`, `populated`, `error`, `offline`, `disconnected`, hover/pressed/focused/disabled).

---

## Step 5 — Verify Slint `1.19.1` Capabilities Before Relying on Effects

Confirm every visual effect compiles cleanly and renders honestly under Harmonia's exact `slint = "1.19.1"` configuration (`backend-winit`, `renderer-femtovg`, `renderer-software` fallback):
- **Permitted**: `#RRGGBBAA` glass translucency, `clip: true`, selective `backdrop-blur` on floating overlays only, static `drop-shadow-*` on elevated overlays, clipped `1px` top specular highlight lines, animated `x`/`y`/`width`/`height` clipped zoom.
- **Avoid / Forbidden**: Skia-only `inner-shadow-*`, `transform-scale-*`, fake blur over opaque flats, continuous idle loops, or adding unstable features (`slint/mcp`, `renderer-skia` lockfile drift) to production `Cargo.toml`.

---

## Step 6 — Run Skills & Capture Real Multi-Resolution Screenshots in Isolation

1. Run `.agents/skills/anti-slop-audit/SKILL.md` item by item (items 1–11, citing `.agents/skills/anti-slop-audit/references/nielsen-heuristics.md` and `harmonia-slint-notes.md`).
2. Run `.agents/skills/frontend-design-review/SKILL.md` Mode 1 using `references/harmonia-slint-mapping.md` (Three Pillars: Frictionless, Quality Craft, Trustworthy).
3. Run isolated build checks (`cargo fmt --check`, `cargo check --locked`, `cargo test --locked`) and capture fresh screenshots via Harmonia's isolated loopback-only `--verify-screenshots` runner across compact (`1280×720`), standard (`1366×768`), and spacious + Queue (`1600×900`) viewports, exercising real navigation, track playback, search, devices/QR, dialogs, empty/error states, and Settings.
4. Visually inspect every generated screenshot using `read_file`.

---

## Step 7 — Verify Russian (Default) & English Localization Without Clipping

- Confirm application launches cleanly in **Russian (`ru`)** by default with zero mixed English remnants, broken pluralization, or leaked machine strings.
- Confirm switching to **English (`en`)** updates every surface consistently (nav, top bar, search placeholder, status labels, counts, empty states, context menus, dialogs, player, queue, settings).
- Check Russian string expansion (+20–35% width vs English) across `1280×720` and `1366×768` captures: zero text clipping, overlapping icons, wrapped single-line buttons, or fixed narrow boxes truncating labels.

---

## Step 8 — Report Remaining Defects Honestly

Do **not** declare `"looks fine"` or hide compromises behind broad claims:
- State exact pass/fail checks from `anti-slop-audit` and `frontend-design-review`.
- List every unexercised state, visual imperfection, contrast edge case, focus/keyboard gap, or text truncation still remaining after verification, paired with exact file paths and reproduction conditions.
