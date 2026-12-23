# Liquid Glass in a web view on macOS

What works, and what doesn't, when a Tauri app with a `WKWebView` uses Apple's glass. Tried on macOS 27.0 on an M1. GLASSROOM's own choices have moved on since: [decisions.md](decisions.md), entries 026, 032 and 046, say what the app does now.

---

## 1. Four kinds of glass, and where each belongs

Many glass interfaces look muddy because they use one heavy blur everywhere. Apple's own design keeps four materials apart:

| Archetype | Optical Physics | CSS / Native Recipe | Where to Use in GLASSROOM |
| :--- | :--- | :--- | :--- |
| **1. Clear / Crystal Glass** *(High Transmission)* | Minimal diffusion, preserves underlying shapes/colors, defined by crisp specular rim lighting rather than opacity. | Native `NSGlassEffectView` (`Clear` / `_variant = 1`), `--bg-canvas: transparent`, structural fill `0.035–0.14`, light `blur(6px) saturate(145%)`, bright top bevel `inset 0 1px 0.5px`. | Root window canvas, floating Mission Sidebar, frameless chat stage. |
| **2. Liquid Glass** *(Optical Lens / Functional Chrome)* | High vibrancy + moderate crisp blur + curved wet top meniscus + asymmetric directional rim + cursor-tracking specular glare + spring physics. | Fill `0.06–0.18`, `backdrop-filter: blur(12px) saturate(210%) brightness(1.05)`, curved `::before` meniscus, cursor-tracked `::after` glare (`mix-blend-mode: overlay`), `isolation: isolate`. | Floating controls only, such as the `ComposerDock`. *(Apple HIG: never wrap every content card in Liquid Glass.)* |
| **3. Frosted Glass** *(High Diffusion / Isolation)* | Heavy diffusion that intentionally flattens busy background contrast so dense code/data stays 100% readable. | Higher fill `0.48–0.56`, `blur(16–22px) saturate(170%)`, clean elevated shadow. | Temporary foreground sheets & popovers ONLY: `DiffDrawer`, `ModelInspector`, `MemoryPopover`, `VoicePopover`, `DevSimulator`. |
| **4. Blur / Vibrancy Glass** *(Legacy Flat Blur)* | Uniform behind-window Gaussian blur (`NSVisualEffectView`) with no optical edge lensing or dynamic luminance adaptation. | `NSVisualEffectView` (`UnderWindowBackground`, `BehindWindow`, `Active`). | Automatic fallback on macOS <26 inside `tauri-plugin-liquid-glass`. |

---

## 2. What `NSGlassEffectView` offers on macOS 27

Read from AppKit at run time with `class_copyPropertyList`. The internal properties are undocumented and can change with any update:

### `NSGlassEffectView`
- **Public Properties:** `style`, `cornerRadius`, `cornerConfiguration`, `tintColor`, `effectIsInteractive`, `contentView`, `clipsToBounds`, `layoutDeferredDueToClosedWindow`
- **Internal properties:**
  - **`_variant` / `_subvariant`** (`set_variant:` responds `true`; `setVariant:` is `false`) — Selects Apple's 24 native glass presets (`0 = Regular`, `1 = Clear`, `2 = Dock`, `8 = ControlCenter`, `16 = Sidebar`, `17 = AbuttedSidebar`, `18 = Inspector`, `23 = CartouchePopover`).
  - **`_scrimState`** (`set_scrimState:` responds `true`) — Controls Apple's adaptive dark/light contrast scrim laid behind text; lowering/disabling scrim increases raw transparency.
  - **`_subduedState`** — Governs the **inactive-window clouding problem**: when a macOS window loses key focus (e.g., while GLASSROOM sits visible beside VS Code or Antigravity), AppKit engages `_subduedState` and dulls/opacifies the glass. Overriding or keeping the window active preserves live crystal clarity when monitoring side-by-side.
  - **`_contentLensing`** — Native optical edge-lensing toggle inside Apple's compositor.
  - **`_adaptiveAppearance`** — Dynamic background luminance compression (inherited from visionOS glass).
  - **`_tintOpacityReduced`** — Reduces tint density for purer uncolored glass.
  - **`_scrollPocketElementStyle`** — Native Tahoe scroll-edge fade pocket (the native counterpart to our CSS `mask-image` scroll-edge fade on `.pane-feed`).
  - **`_backdropGroupName` / `_groupIdentifier`** — Groups multiple glass views cleanly in WindowServer.

### `NSGlassEffectContainerView`
- **Properties:** `contentView`, `spacing`, `_vibrantBlendingStyleForSubtree`, `layoutDeferredDueToClosedWindow`
- **Why it matters:** Merges neighboring native glass views within `spacing` into a single GPU compositor pass, preventing seam halos and redundant blur passes.

---

## 3. Rules that held up

### A. Never Double-Stack Alpha or Blur
- Stacking a `0.14` canvas veil under a `0.30` sidebar yields `~40%` paint; stacking `0.62` under `0.82` yields `93.2%` solid opaque white.
- Applying CSS `backdrop-filter: blur(28px)` on top of an already-blurred native `NSGlassEffectView` turns crisp refraction into gray fog.
- **Rule:** Keep `html`, `body`, `#root`, and `--bg-canvas` at `transparent`. Let native `NSGlassEffectView` (`Clear`) provide Layer 0 vibrancy; keep CSS blur light (`6px` structural / `12px` floating lenses) with high saturation (`190–210%`).

### B. Edge Lighting Sells Solidity (Not Background Opacity)
Real glass at `5–15%` fill feels unmistakably tangible when lit along its bevels:
1. **Asymmetric Directional Rim:** Light hits from top-left → brightest hairline on top (`inset 0 1px 0.5px rgba(255,255,255,0.90)` light / `0.30` dark), softer side edges, and a subtle bottom internal caustic (`inset 0 -1px 1.5px rgba(255,255,255,0.32)` light / `0.10` dark).
2. **Wet Poured-Resin Meniscus (`::before`):** Soft top-half white linear gradient fading to `0%` around `38–42%` height.
3. **Interactive Cursor Glare (`::after`):** Soft radial spotlight following pointer X/Y in `mix-blend-mode: overlay` (mirrors visionOS eye-tracking specular sheen). **Since ADR-046 without the blend mode:** `overlay` can hardly be seen on dark surfaces. The light now lies under text and glass (`.cursor-light`).

### C. Legibility Over Arbitrary Desktop Wallpapers (visionOS Rules)
- **Synchronize Native Appearance:** Always call `window.set_theme(Some(Theme::Light | Theme::Dark))` (`set_window_theme`) in lockstep with `data-theme`. If `NSWindow.appearance` disagrees with CSS ink, light text ends up on light frost (or dark on dark).
- **Combat Optical Halation:** Bright background light bleeds slightly into thin letterforms on clear glass. Use crisp high-contrast ink (`rgba(10,13,20,0.95)` light / `rgba(255,255,255,0.97)` dark), avoid thin `<400` weights, and apply a whisper-subtle opposing text halo (`--glass-text-halo`) on frameless body text.
- **Keep Accents Saturated:** Desaturated pastel text disappears into colorful wallpapers; use crisp semantic accents (`sage`, `cobalt`, `amber`, `rose`) for sender labels, status indicators, and diffs.
- **Scroll-Edge Dissolve (`mask-image`):** Use linear-gradient `mask-image` on scrolling feeds (`.pane-feed`) so scrolling messages dissolve smoothly into the clear glass instead of hard-clipping against floating headers/composers.

### D. Micro-Grain & Anti-Banding (Optional Refinement)
- Large low-alpha translucent gradients over dark wallpapers can show 8-bit color banding.
- **Best practice in WebKit:** If subtle frosted texture is ever desired, use a **static pre-baked tiny repeating data-URI noise tile (`1.5–3%` opacity)** rather than a live SVG `<feTurbulence>` filter, which forces expensive per-frame CPU/GPU rasterization in `WKWebView`.

### E. WebKit (`WKWebView`) Performance & Refraction Guardrails
1. **`isolation: isolate`** on every `.liquid-glass` container prevents Safari/WebKit from invalidating pixels outside the glass boundary during repaints.
2. **Never animate `backdrop-filter` or `filter` directly** — animate only GPU-composited `transform` and `opacity` to hold 60–120 FPS during concurrent Dual Split-View token streaming.
3. **Avoid `backdrop-filter: url(#svg-displacement-map)` in `WKWebView`:** While Chromium supports SVG `<feDisplacementMap>` lensing on `backdrop-filter`, WebKit still exhibits coordinate misalignment and filter dropouts on macOS. Rely on native `NSGlassEffectView` (`Clear` / `Dock` / `ControlCenter`) for true GPU refraction.
4. **Zero Gutter Artifacts:** Never pair a full-height `border-right` on an outer rail with a floating rounded sidebar that has a left margin—it creates an unintended thin vertical strip. Keep `.icon-rail` borderless and transparent flush beside `.mission-sidebar`.
5. **Accessibility (`prefers-reduced-transparency: reduce`):** Always map glass tokens to solid high-contrast surfaces and disable `backdrop-filter` when macOS Reduce Transparency is enabled.

---

## 4. In GLASSROOM, and what could be tried

- **Active Default:** `GlassMaterialVariant::Clear` (`src-tauri/src/lib.rs`) + pure `transparent` canvas + live **Settings → Native macOS Liquid Glass Clarity** switcher (`Clear`, `Dock Crystal`, `Control Center`, `Regular`) via `set_glass_variant` (`src-tauri/src/commands.rs`).
- **Ideas, not decided:**
  1. **Keep Glass Active When Unfocused:** Experiment with keeping `NSGlassEffectView` vibrant (`_subduedState = 0`) when GLASSROOM is parked side-by-side next to VS Code / Antigravity so it never clouds over while monitoring delegated frontier runs.
  2. **Native Scrim Toggle (`_scrimState`):** Test exposing a "Pure Crystal (Zero Scrim)" vs "Adaptive Contrast Scrim" toggle in Settings for ultra-bright wallpapers.
  3. **Subtle 2% Micro-Grain Option:** Optional cached noise tile on frosted drawers (`DiffDrawer`, `MemoryPopover`) to eliminate dark-mode gradient banding.
