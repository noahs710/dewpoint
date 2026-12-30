# Dewpoint — Human Interface design system (Windows)

Owner direction, 2026-12-29: redesign the entire interface using Apple's Human Interface Guidelines, especially Design principles and Designing for macOS, adapted to a Windows desktop app. This document is the visual/interaction acceptance rubric for the redesign. The earlier Nocturne Acid document describes a historical implementation, not the new material hierarchy.

## Source of truth

- [Design principles](https://developer.apple.com/design/human-interface-guidelines/design-principles): prioritize people's actual tasks, predictable actions and clear feedback, accessible interactions, and careful craft.
- [Designing for macOS](https://developer.apple.com/design/human-interface-guidelines/designing-for-macos): desktop-appropriate density, resizable/fullscreen layouts, precise mouse/trackpad input, keyboard navigation and personalization.
- [Materials](https://developer.apple.com/design/human-interface-guidelines/materials): separate the functional control/navigation layer from the underlying content, reserve translucent glass for appropriate surfaces, choose opacity/contrast for legibility.
- [Layout](https://developer.apple.com/design/human-interface-guidelines/layout), [Sidebars](https://developer.apple.com/design/human-interface-guidelines/sidebars), [Toolbars](https://developer.apple.com/design/human-interface-guidelines/toolbars): recognizable structure; responsive stacking and overflow; reveal details only when needed.
- [Typography](https://developer.apple.com/design/human-interface-guidelines/typography), [Labels](https://developer.apple.com/design/human-interface-guidelines/labels), [Color](https://developer.apple.com/design/human-interface-guidelines/color): readable hierarchy, purposeful semantic colors, no color-only state.
- [Buttons](https://developer.apple.com/design/human-interface-guidelines/buttons), [Segmented controls](https://developer.apple.com/design/human-interface-guidelines/segmented-controls), [Sliders](https://developer.apple.com/design/human-interface-guidelines/sliders): recognizable, consistent controls with obvious selected, disabled, focused and pressed states.
- [Accessibility](https://developer.apple.com/design/human-interface-guidelines/accessibility), [Motion](https://developer.apple.com/design/human-interface-guidelines/motion): support keyboard and alternate inputs, legible text and contrast, functional animation, no redundant motion.
- [Alerts](https://developer.apple.com/design/human-interface-guidelines/alerts), [Feedback](https://developer.apple.com/design/human-interface-guidelines/feedback), [Charts](https://developer.apple.com/design/human-interface-guidelines/charts): concise relevant status, interruption proportional to importance, truthful displays with units/labels and accessible summaries.

This is a native Rune Windows implementation inspired by those principles, not an Apple framework or claim of official Apple conformance. Do not redistribute Apple fonts or symbols; keep licensed project fonts and icons, native Windows window controls, keyboard conventions and accessibility APIs. Local themes, text scale, material customization, opacity, and reduced-motion preferences remain available.

## Visual architecture

Owner review on December 29, 6:54 PM ET rejected the flatter first HIG candidate and chose more authentic Liquid Glass. See [Meet Liquid Glass (WWDC25)](https://developer.apple.com/videos/play/wwdc2025/219/) for the optical direction, and continue following the [Materials](https://developer.apple.com/design/human-interface-guidelines/materials) distinction between regular legible functional glass and standard content materials. Formatting follows the Apple typography and layout guidance: use consistent type levels, logical spacing, title case where appropriate, and a calm alignment grid. This is a Windows-native visual interpretation, not Apple system material or proprietary assets.

1. **Canvas:** a rich, dark, luminous theme atmosphere, with legible long-lived viewing surfaces. Show enough local color and light variation through the material to create visible depth without competing with temperature or chart content.
2. **Content:** softly tinted, translucent standard-material surfaces for primary readings, charts, lists, settings and editing workspaces; avoid the flat charcoal look rejected in the first HIG prototype. Use grouping, whitespace, dividers and hierarchy instead of glowing borders on every block. Reserve vibrant brand colors for selected states, data and deliberate accents.
3. **Controls and navigation:** distinct translucent glass layer that visibly transmits backdrop color, bends in-app light near edges where the renderer supports it, and has restrained directional specular highlights and depth. Keep material and geometry consistent from sidebar and toolbar to floating HUD, sheet and notification. No content-sized glass lens on every passive card. Legibility wins over transparency; maintain contrast at custom tint/opacity levels where possible.
4. **Hierarchy:** page title, dominant purpose, grouped related controls; typography and spacing establish priority. Common actions first; advanced technical options folded but searchable. Give one principal action visual emphasis per context without burying safety or cancel actions.
5. **Interaction:** passive cards do not rise, expand, blur or flash on hover. Interactive controls have modest visual feedback and visible keyboard focus without moving surrounding content. Use motion to explain state changes, respect reduced motion, never add latency to physical feedback.
6. **Meaning:** active, stale, pending, confirmed, disabled, failed and disconnected states use words or icons as well as color; never claim command success before the existing readback or receipt supports it. Actual samples and planned targets remain separate. Preserve stop availability, existing device scopes, thermal checks, wake behavior and all owner control pathways.

Owner feedback on December 29, 7:45 PM ET: Clear should be materially distinct from Smoked and Dark. Clear uses neutral backing without a colored interior wash, minimal opacity constrained by text legibility, and retained edge refraction. Use labeled sliders for numeric appearance options: true percentage ranges where supported and discrete detents for the existing saved navigation glass choices. Named presets remain available; categorical choices remain buttons.

## Surface checklist (implementation / test gates)

| Surface | Acceptance |
|---|---|
| Window shell / theme / sidebar / toolbar | Cohesive content and glass hierarchy; titles, navigation, custom themes, keyboard, resize, fullscreen and native Windows controls retained. |
| Control Deck and HUD | Current temperature, state, active slot, primary start/stop and feedback glanceable; adaptive layout, placement controls, caption legibility, no fake readings. |
| Curve Studio / Flash Profiles / Mood Lights | Legible preview/chart, selection and edit state, meaningful groups, toolbars, sliders and inputs; editing, sharing and device guards preserved. |
| Session History / Replay / Reports / Compare / Progress / Achievements | Structured content and navigation, available measurements and units, visible selected state and meaningful empty states; no data/scoring change. |
| Settings / Appearance / Hands-Free / AI / Coach | Common controls first, aligned readable groups, accessible search/disclosure; actual model/hardware/recording status accurate, saved preferences and GPU runtime preserved. |
| Device picker / overlays / alerts / notices / confirmation dialogs | Readable material, short titles and actions, clear selected/disabled/pending states, reachable cancel/stop, appropriate z-order and narrow sizing. |

## Verification before promotion

- Review source diff by surface and ensure no physical command admission, saved data format, voice inference, telemetry or safety behavior changed unintentionally.
- Run all device-free core and Rune suites with locked dependency versions; new rendered interaction tests must reflect actual control reachability, not merely text.
- Check headless screenshots at normal desktop, minimum/narrow and ultrawide sizes; inspect selected representative screens, and record exactly which views and scale were actually tested. Verify content doesn't clip and primary controls are accessible. Avoid any claim of exhaustive visual perfection from automated geometry alone.
- Smoke the optimized app on a private non-input Windows desktop, no microphone, hardware operations or real data. Compare startup/renderer resource behavior where evidence exists; don't sacrifice responsiveness for glass.
- Package a separate local candidate, preserving the accepted Small Whisper Auto GPU test data; public version and installed stable app unchanged until owner authorizes release.
