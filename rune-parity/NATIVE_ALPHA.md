# Native Windows glass/opacity parity contract (source-only)

## Original Dewpoint visual intent

- crates/dewpoint-desktop/src/main.rs configures undecorated, transparent main viewport.
- crates/dewpoint-desktop/src/app.rs:2016-2069 clears [0;4], clamps settings.window_opacity and invokes ui.set_opacity() before the wallpaper/sidebar/topbar/body. This is paint-level opacity (not native HWND global alpha). Input and layout remain intact. Overlay contexts rendered separately may have different opacity inheritance; compare before claiming exact parity.
- crates/dewpoint-desktop/src/widgets.rs:329+ paints one continuous wallpaper mesh. Current Rune main view has a root gradient and an opaque wallpaper image; dimming both reveals a duplicate overlapping base. Native-alpha root should have no opaque fill/gradient and only one wallpaper base.
- crates/dewpoint-desktop/src/hud.rs:99-154 configures a separately transparent, borderless, topmost, resizable HUD. Its paint_card at 348-399 changes only glass/shadows/rim/gloss/LED accent alpha using hud_opacity; foreground labels and controls are not multiplied.
- Legacy HUD Win32 region/caption code at hud.rs:480-625 uses owned-HWND region clipping, rounded corners, DWM attributes, hit testing and nonactivating work-area placement. Rune's transparent DWM swapchain alone is not equivalent to that native shaped hit region.
- Core Settings MIN_OPACITY=0.35 and default both 1.0; core rejects nonfinite changes, clamps finite. Separate sliders must remain independent and request persistence only through explicit approved core action when a real owner exists.

## Pinned Rune capabilities and limits

1. Per-pixel desktop composition: SDK crates/rune-host/src/window/spec/options.rs:67-121,267-295 passes transparent to winit; a transparent Windows DX12 DirectComposition route requests WS_EX_NOREDIRECTIONBITMAP. crates/rune-host/src/render/device.rs:193-198 defaults to DxgiFromVisual, overridden by WGPU_DX12_PRESENTATION_SYSTEM. Do NOT force hwnd because its plain HWND swapchain is opaque-only.
2. crates/rune-host/src/render/translucency.rs:1-30 explicitly accepts only DX12 composition-capable alpha on Windows. crates/rune-host/src/window/host/create/surface.rs:686-710,754-775 selects offered translucent alpha or opaque fallback; request alone is not proof. crates/rune-gpu/src/dx12/swapchain/policy.rs:378-390 maps premultiplied to DXGI premultiplied; plain HWND maps unspecified. crates/rune-runtime/src/runtime/paint/blend.rs:193-225 transparent clear is zero alpha unless opaque fallback latched.
3. Actual whole-window opacity API: crates/rune-el/src/el/tx/window.rs:235-245 exposes Tx::set_window_opacity, and crates/rune-host/src/window/handle/appearance.rs:114-145 exposes WindowHandle::set_opacity and live binding. On Win32 crates/rune-host/src/platform/win32/opacity.rs applies WS_EX_LAYERED and SetLayeredWindowAttributes(LWA_ALPHA) to the HWND, tracks style ownership, and restores at alpha 1. This scales the whole composed native result, including HUD text and controls. It is not the original setting semantics. Interaction with DirectComposition's no-redirection bitmap is not established by headless tests; do not introduce it, zero-alpha disabling input, or layered-window transitions for these settings.
4. Source-compatible dynamic paint opacity: crates/rune-el/src/el/visuals/paint.rs:463-487 provides El::dim(alpha) which independently multiplies each built paint leaf and does not isolate a group or change hit-opacity. Build full main root (single wallpaper child and all intended main paint children) and call .dim(opacity_model.value(true)) at the end of each relevant state-driven view rebuild; no OS opacity call. Caveat: pixels/colors/layout may not be bit-identical to egui; separately verify modal layers. El::layer_opacity and ordinary El::opacity instead composite groups/hit state and are not preferred for this parity path.
5. HUD existing rune-preview/src/hud_view.rs applies fill/shadows/gloss factors to its own independent HUD model before drawing content. Preserve this. No .dim on HUD root, no whole-HWND fade. native_opacity_candidate.rs includes source-derived factors for exact alpha alignment, including rounded u8 shadow alpha and LED ring curve. Actual color/mix/layout still renderer responsibility.
6. For dynamic transparent mode (separate capability selection, not slider), WindowHandle::set_transparent or Tx::set_window_transparent reconfigure native host. Prefer initial transparent WindowOptions on a deliberately authorized separate native QA preview; no need to toggle surface when sliders move.

## Candidate tests (no native window)

rune-preview/src/native_opacity_candidate.rs compiled and passed 4/4 pure/CPU tests with actual isolated pinned Rune rlib librune-f53f0fb8cca0c931.rlib:
- per-leaf paint_alpha changes; layer/hit opacity remain 1.
- headless Runtime transparent clear equals zero and generated paint instance has alpha 0.5; no real window or GPU.
- HUD card coefficients/independent content multiplier and defensive clamps.
- transparent vs opaque option and evidence gate.

An output PNG or successful hardware headless capture is not DWM-native verification.

## Deferred owned native QA (only after separate authorization)

1. Use a uniquely named isolated preview, inert synthetic snapshot, no real Store, BLE, mic, global shortcut or tray. Confirm GPU validator startup policy scoped to preview child; never change driver/desktop registry. Start transparent DxgiFromVisual; verify actual selected DX12 GPU and premultiplied surface mode, not just WindowOptions.
2. Show preview against a controlled nonblack/contrasting stripe or checker backdrop created by owned fixture (not user's wallpaper change). Compare captured full desktop composites at main opacity 1.00/0.68/0.35 and HUD independently 1.00/0.68/0.35. Check backdrop visibility and exact overlap/fade behavior; verify HUD text and controls remain readable/unchanged while card fades. Preserve both screenshot and source settings.
3. Test main/hud independence, actual transparent corners/no black border, backdrop changes, normal and fractional DPI, resize/drag/hit testing (text/buttons vs caption), close/reopen and native focus/taskbar. Native-shaped corners and passthrough remain separate acceptance gate; no claim merely because transparent pixels look correct.
4. If DWM alpha fails or fallback opaque is selected, label OpaquePreview; do not combine automatic whole-HWND layered-alpha workaround with a no-redirection DComp surface without a separate controlled validation.
5. Close only owned preview windows/fixture after run. Leave real app, current user data, display/HDR, driver and OS settings untouched.
