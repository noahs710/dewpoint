# Liquid glass surfaces (Dewpoint 1.2)

Reference: https://liquidglassdesign.com (six-part glass anatomy: translucent fill, restrained tint, edge rim, specular highlight, shadow, readable label; separate 1px edge ring and top specular inset; saturation keeps backdrop colours from going muddy; refraction/lensing strongest at the rim and flat in the middle; limited dispersion; motion restraint).

## Shared surfaces (`glass_surface_candidate.rs`)

- `panel(p)`: tinted base fill + multi-stop angled linear gradient (rim sheen, smoke interior, subtle theme bloom bounce), directional border linear gradient (pearl specular top-left to accent bottom-right), three inset shadows (top specular line, inner dark depth, bottom refraction bounce) and two outer shadows (contact + ambient). Hover: brighter rim, 1.045 brightness, 1.0035 scale, 0.16 s / 0.26 s eased motion, `hover_motion_within` for child controls. Backdrop blur uses saturate 1.34 + contrast 1.018 only when `sigma > 0` (glass levels 0/12/26 keep exact sigma, no blur delay).
- `lens(node, p)`: active lens surface with stronger top-left pearl rim, primary/secondary gradient depth, specular and refraction inset shadows, contact shadow, crisp hover border/brightness/scale. Backdrop saturate 1.42 + contrast 1.02 at `sigma * 0.55`.

## Palette helpers (`palette.rs`)

Existing fields, `THEMES` ids/names/values and persisted ids unchanged. Added `Palette::is_light()`, `Palette::ink()`, `Palette::pearl()`. Current themes are dark so `ink()` equals the existing near-white text colour; a future light theme gets dark ink automatically.

## HUD card and captions (`hud_view.rs`, `hud_native.rs`)

- `hud-card`: authored fill alpha unchanged (clear 0.14 / mica 0.64 semantics preserved for native material fallback), directional pearl/LED border, top specular + inner depth + bottom LED refraction inset shadows, subtle outer shadow, layered top sheen, inner glass rim ring, bottom bounce and top hairline. No backdrop blur on the HUD card itself; native material leaf remains scoped.
- `subtitle_layer`: dark layered glass card with linear sheen, directional accent/pearl border, inset highlight, inner depth, bottom accent bounce and outer shadow.
  - Heard: primary accent, normal emphasis.
  - Heard partial: primary/secondary mixed accent, lighter fill, live dot.
  - Voice result: secondary accent, reply emphasis (stronger border/fill, 3 px rail).
  - AI reply: iris accent, reply emphasis.
  - Transcript: primary/gold mixed accent, notice emphasis, "TRANSCRIPT / NOT A COMMAND".
  - Coach: primary accent, reply emphasis, title "VOICE COACH"; `HudSubtitleState::set_coach(String, Instant)`.
- Layout/reserve and title-at-top rule unchanged so captions stay inside card/viewport at 300/470/640 widths and 1/1.25 scale; read newest words via stick-bottom scroll when constrained.

## Constraints

- Do not add blur/transition delay to page roots or change `main.rs` tab root `Transition::none()`.
- No refracted backdrop shader exists in the Rune SDK; rim gradients and inset highlights approximate lensing.
