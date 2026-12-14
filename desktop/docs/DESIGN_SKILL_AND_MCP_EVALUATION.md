# Harmonia Desktop — Design Skill & Slint MCP Evaluation Report

Date: 2026-11-25  
Target Application: `D:\harmonia\desktop\` (`harmonia-desktop v0.1.0`, Rust + `slint = "1.19.1"`)  
Scope: Pre-redesign process research, security/stack audit, Slint MCP compatibility verification, and minimal project-local installation under `D:\harmonia\.agents\`. Zero application code or `Cargo.lock` files were modified.

---

## Phase 1 — Evaluation of Anti-AI-Slop & UI Design Skills

All five candidate repositories were inspected directly at pinned upstream commits (checked 2026-11-25).

| Repository | Pinned Commit & License | Structure & Runtime | Antigravity Compatibility | Security / Telemetry / Dependencies | Fit for Rust + Slint Desktop | Verdict |
|---|---|---|---|---|---|---|
| `taylorwinfield/ux-ui-skills` | [`cac4dff479b8143924e8d55cc0ade94d7f1f028e`](https://github.com/taylorwinfield/ux-ui-skills/tree/cac4dff479b8143924e8d55cc0ade94d7f1f028e) (MIT) | Pure Markdown (`SKILL.md`, `ACCEPTANCE.md`, 5 judgment references, 6 doc templates). Zero runtime scripts required (`bin/lint_skills.py` is dev-only). | Native `.agents/skills/<name>/SKILL.md` YAML frontmatter matches Antigravity discovery directly. | Zero network calls, zero binaries, zero telemetry, zero hooks. | **High.** Framework-agnostic rules enforce real token grounding (`theme.slint`), complete state matrices (empty/loading/error/offline), 11 explicit AI-slop checks (`anti-slop-audit`), Russian/English copy & plural precision, and keyboard/FocusScope discipline. | **Install (`anti-slop-audit`)** |
| `microsoft/skills` (`frontend-design-review`) | [`47eb3888eb42aef074fcb617931bf6e5934e45d9`](https://github.com/microsoft/skills/tree/47eb3888eb42aef074fcb617931bf6e5934e45d9) (MIT) | Pure Markdown (`SKILL.md` + 4 `references/*.md`: `quick-checklist`, `review-output-format`, `review-type-modifiers`, `pattern-examples`). | Native `.agents/skills/frontend-design-review/SKILL.md` YAML frontmatter supported cleanly. | Zero scripts, zero binaries, zero telemetry, zero external calls. | **Medium-High.** Three Quality Pillars (**Frictionless / Quality Craft / Trustworthy**) and Blocking/Major/Minor output map cleanly once paired with a Slint mapping note (Design System -> `HARMONIA_DESIGN_SYSTEM.md`; Tokens -> `theme.slint`; Accessibility -> `FocusScope`/`accessible-*`). Mode 2 CSS/Storybook/Figma references must be deferred to our local mapping. | **Install (`frontend-design-review`)** |
| `pbakaus/impeccable` | [`9e460a87ef338ee9d12c7beed8fedc597a5af5f7`](https://github.com/pbakaus/impeccable/tree/9e460a87ef338ee9d12c7beed8fedc597a5af5f7) (v4.11.0, Apache-2.0) | Markdown + shell/batch engine launchers (`scripts/impeccable`, `scripts/impeccable.cmd`), 1.1 MB `font-index.json`, browser overlay JS, agent TOMLs, `.gemini/settings.json` hooks. | Supports `.agent/` and `.agents/`, **but** CLI hooks/scripts target web workflows and engine binary execution. | Downloads precompiled native engine (`impeccable-windows-x64.exe`) into `%USERPROFILE%\.impeccable\bin\`; fetches visual directions from `impeccable.style` with telemetry unless opted out (`telemetry: false` / `DO_NOT_TRACK=1`); hooks auto-run on tool/turn boundaries. | **Low for automated tooling.** Automated detector (`detect`), live preview (`live`), Chrome overlay, and even its desktop critique rubric explicitly target HTML/CSS/Electron/CEF/WebView2 (`--remote-debugging-port=9222`), not Slint. Only conceptual principles (`craft-floor.md`: ban nested cards, eyebrow kickers, gradient text, decorative blur) carry value—already captured cleanly in Markdown docs without binaries. | **Do NOT install** |
| `phcodesage/anti-slop-atlas` | [`011ef0c086f7a3e7054e3f95a26e2b6fbfe1fb18`](https://github.com/phcodesage/anti-slop-atlas/tree/011ef0c086f7a3e7054e3f95a26e2b6fbfe1fb18) (CC0-1.0) | Awesome-list catalog (`README.md`, `CONTRIBUTING.md`, `LICENSE`, `assets/banner.svg`). Zero `SKILL.md` or rules. | Not an installable Agent Skill package. | None (static documentation). | **Reference only.** Useful as an upstream reading index for humans, adds no executable review discipline on its own. | **Reference only** |
| `google-labs-code/stitch-skills` | [`75f4696f162000fb69fca6a31489b5b21d47a506`](https://github.com/google-labs-code/stitch-skills/tree/75f4696f162000fb69fca6a31489b5b21d47a506) (Apache-2.0) | Plugin suite (`plugins/stitch-design`, `stitch-build`, `stitch-utilities`) tied to external Stitch MCP (`stitch.withgoogle.com`). | Plugin format compatible conceptually, but hard-depends on remote Stitch MCP tools (`list_projects`, `get_screen`). | Requires authenticated external Google Stitch service + `web_fetch`. | **Incompatible for build/code.** Output skills target React/Vite/Tailwind/shadcn/React Native/Remotion. Only the semantic `DESIGN.md` documentation concept aligns with Phase 4. Must **not** be added as a project dependency. | **Exclude** |

---

## Phase 2 — Slint `1.19.1` Testing Backend & Embedded MCP Evaluation

### 1. Upstream Sources & Version Alignment

Inspected directly at tag `v1.19.1` in `slint-ui/slint` (matching `D:\harmonia\desktop\Cargo.toml` -> `slint = "1.19.1"` and `D:\harmonia\Cargo.lock` -> `i-slint-backend-testing = "1.19.1"`):
- `internal/backends/testing/README.md` (`v1.19.1`)
- `docs/development/mcp-server.md` (`v1.19.1`)
- `internal/backends/testing/mcp_server.rs` (`v1.19.1`)
- `api/rs/slint/Cargo.toml`, `internal/backends/selector/Cargo.toml`, `internal/backends/testing/Cargo.toml` (`v1.19.1`)

### 2. Supported Capabilities vs. Missing Operations (`v1.19.1`)

Verified from `TOOLS` in `internal/backends/testing/mcp_server.rs` (`18` tools total):

| Capability | Status in Slint `1.19.1` MCP | Exact MCP Tools / Notes |
|---|---|---|
| **UI Tree Inspection** | Supported (requires `SLINT_EMIT_DEBUG_INFO=1` at build) | `list_windows`, `get_window_properties`, `get_element_tree`, `find_elements_by_id`, `query_element_descendants` |
| **Element Properties & State** | Supported (`@testable` properties & accessible metadata) | `get_element_properties`, `set_element_value` |
| **Screenshots** | Supported (returns inline base64 PNG) | `take_screenshot` |
| **Clicking / Pointer Input** | Supported | `click_element`, `drag_element`, `hover_element`, `move_pointer`, `scroll_element`, `dispatch_pointer_scroll` |
| **Keyboard / Accessibility** | Supported | `dispatch_key_event`, `invoke_accessibility_action` |
| **Event Recording** | Supported | `start_event_recording`, `stop_event_recording` |
| **Window Resizing** | **NOT Supported** | No `resize_window` or `set_window_size` tool exists in `v1.19.1` `TOOLS`. Resizing must still happen via application logic or OS/window harness (`Window::set_size`). |

### 3. Protocol, Antigravity Compatibility & Operational Realities

- **Transport**: Embedded **Streamable HTTP** JSON-RPC 2.0 endpoint (`POST http://127.0.0.1:<SLINT_MCP_PORT>/mcp` or `/`), stateless (no batch requests), origin-checked to `localhost` / `127.0.0.1` / `::1`, zero auth.
- **Antigravity Compatibility**: Antigravity supports Streamable HTTP servers in `mcp_config.json` (`"url": "http://127.0.0.1:<port>/mcp"`). **However**, Slint MCP is **embedded inside the GUI binary itself**, meaning it only starts while a `slint/mcp`-compiled app runs with `SLINT_EMIT_DEBUG_INFO=1` and `SLINT_MCP_PORT=<port>`. Pre-registering an always-enabled HTTP plugin entry in `.agents/` causes failed connections whenever the GUI app is not running in MCP debug mode.
- **Headless Flag Caveat**: Upstream docs explicitly warn that `SLINT_BACKEND=headless` is *"an unstable, MCP-oriented entry point"* for automation only, not production, and `mcp` implicitly enables `renderer-software` (`i-slint-backend-selector/Cargo.toml:93`) rather than Harmonia's `FemtoVG` OpenGL/blur path unless an accelerated backend renders the window.

### 4. Empirical Build & Lockfile Check on Harmonia (`--locked`)

Upstream Slint documentation states:
> *"Do not add `mcp` to the `[features]` section of your `Cargo.toml` — use the `--features` flag on the command line instead."*

Empirical check executed without mutating any project file:
```powershell
cargo check --manifest-path D:\harmonia\desktop\Cargo.toml --features slint/mcp --locked --offline
```
**Result (exit code 1)**:
`error: no matching package named async-net found`

Inspecting `i-slint-backend-testing/Cargo.toml` (`v1.19.1`) vs. `D:\harmonia\Cargo.lock` confirms:
- `Cargo.lock` currently has `futures-lite`, `httparse`, `slotmap`, `serde`, `serde_json`, `base64`, `image`, and `i-slint-renderer-software`.
- `Cargo.lock` is **missing 7 crates/build-dependencies** required solely by `slint/mcp`:
  `async-net`, `pbjson`, `pbjson-build`, `prost`, `prost-build`, `prost-types`, `protox`.

Therefore, enabling `--features slint/mcp` on `D:\harmonia\desktop` **cannot compile against Harmonia's locked dependency graph** without mutating `D:\harmonia\Cargo.lock` and pulling protobuf codegen + async network server crates into workspace resolution.

### 5. Safest Isolation Decision

1. **Production build remains untouched**: `D:\harmonia\desktop\Cargo.toml` and root `Cargo.lock` stay unchanged; never compile `mcp` into release/production builds.
2. **Do NOT install an active broken MCP entry right now**: Because locked builds exclude `slint/mcp` and no window-resize tool exists in `v1.19.1`, registering an enabled `.agents/plugins/` HTTP server targeting an inactive port adds noise without reliable execution.
3. **Retain & strengthen existing `--verify-screenshots` + `snapshot.rs`**: Harmonia Desktop already ships an isolated, dependency-free screenshot harness (`desktop/src/main.rs` + `desktop/src/snapshot.rs` with strict `--auto-connect` loopback guard, zero-keyring flag, multi-viewport `LogicalSize` capture at `1280×720`, `1366×768`, `1600×900`, and `Window::take_snapshot()`). Future UI redesigns must extend that harness cleanly (including `ru` + `en` locale captures, Home/Detail/Search/Empty/Error states) rather than altering `Cargo.lock`.
4. **Optional Future On-Demand Slint MCP Recipe** (only if a separate non-workspace cargo wrapper or explicit lockfile approval is created later):
   - Run an isolated test process in a separate scratch/harness Cargo project pointing at a local HTTP port (`SLINT_EMIT_DEBUG_INFO=1`, `SLINT_MCP_PORT=18090`, `SLINT_MCP_HOST=127.0.0.1`), never modifying `D:\harmonia\Cargo.lock`.
   - Connect temporarily with Streamable HTTP JSON `{ "mcpServers": { "harmonia-slint": { "url": "http://127.0.0.1:18090/mcp" } } }`.

---

## Phase 3 — Selective Project-Local Installation & Rollback

### Installed Project-Local Artifacts (`D:\harmonia\.agents\`)

Only pure-Markdown, zero-telemetry, zero-script files were added inside the repository:

1. **Primary Anti-Slop Skill** (`taylorwinfield/ux-ui-skills` @ `cac4dff479b8143924e8d55cc0ade94d7f1f028e`):
   - `.agents/skills/anti-slop-audit/SKILL.md`
   - `.agents/skills/anti-slop-audit/references/nielsen-heuristics.md`
   - `.agents/skills/anti-slop-audit/references/harmonia-slint-notes.md`
   - `.agents/skills/anti-slop-audit/UPSTREAM_ORIGIN.md`
2. **Visual Design Review Skill** (`microsoft/skills` @ `47eb3888eb42aef074fcb617931bf6e5934e45d9`):
   - `.agents/skills/frontend-design-review/SKILL.md`
   - `.agents/skills/frontend-design-review/references/quick-checklist.md`
   - `.agents/skills/frontend-design-review/references/review-output-format.md`
   - `.agents/skills/frontend-design-review/references/review-type-modifiers.md`
   - `.agents/skills/frontend-design-review/references/pattern-examples.md`
   - `.agents/skills/frontend-design-review/references/harmonia-slint-mapping.md`
   - `.agents/skills/frontend-design-review/UPSTREAM_ORIGIN.md`
3. **Mandatory Quality Rule**:
   - `.agents/rules/harmonia-ui-quality-gate.md`

User-global directories (`C:\Users\alex-\.gemini\...`) were **not** modified.

### Clean Removal / Rollback

Delete `D:\harmonia\.agents\` and the three specification markdown files (`DESIGN_SKILL_AND_MCP_EVALUATION.md`, `HARMONIA_DESIGN_SYSTEM.md`, `DESIGN_QUALITY_GATE.md`) in `D:\harmonia\desktop\docs\` to revert cleanly with zero side effects on Rust crates or runtime binaries.
