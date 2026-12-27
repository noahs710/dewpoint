# Nocturne Acid glass

The chamber reading is the first thing to see at arm's length. At the desk, the dial, curve editor and history trace should agree on what the colors mean.

## Material and layout

- Keep the wallpaper a single 64 x 40 interpolated mesh. The base runs from `#06060C` to `#0B0A16`. Blue sits behind navigation, orchid above the content and teal at the lower right. Local light around the dial or lantern uses a separate fading mesh.
- Use `show_glass(ui, glass(16), |ui| { ... })` for page panels. It resolves the actual frame bounds and paints the highlight behind content. The 24 pt corner, 1 pt edge, soft shadow (8 pt vertical offset, 32 pt blur) and fading top reflection belong together. Use `glass_tint` for a selected profile or challenge. Keep inset surfaces flat, with 12 to 16 pt corners and `FIELD` under charts.
- Start with 12 pt between panels, 16 to 20 pt inside, 8 pt between controls and 4 pt between related labels. Allow space for both sides of a frame stroke. Use the available inner width inside the frame.
- Use Inter SemiBold for page titles (24), panel titles (16 to 22) and section labels (11.5). Use Inter for body copy (12 to 14), JetBrains Mono for changing readings and chart labels, and Space Grotesk for the wordmark.
- Use `TEXT` for primary copy, `MUTED` (`#C4CCDE`) for supporting text and `DIM` (`#AAB4C8`) for metadata. Avoid fading metadata a second time. Use dark `INK` on filled lime actions.
- Lime `#C8F26B` marks primary actions, selection and planned heat. Aqua `#6FE7E0` marks measured heat and score bars. Use a dashed target on recorded traces and white keyframe outlines in the editor. Keep the thermal gradient on the chamber arc. The gauge has 10 F divisions and a separate target notch.
- Preserve device LED colors, grade and medal colors, warnings and destructive actions. Keep violet and pink for secondary emphasis. Avoid assigning a different color to each number in a breakdown.
- Apply `slider_style` inside a local scope. Use `focus_ring` for custom controls. Disabled buttons get one opacity reduction from egui. Use `sheen` for a continuous highlight within a rounded control.

## Chrome handoff for app.rs

Line numbers refer to the source during this pass. These are recommendations for the chrome owner.

| Location | Change |
| --- | --- |
| `sidebar` ~676, `sidebar_content` ~703 | Use `glass_shadow().as_shape(panel, 24)`, a dark translucent fill, `BORDER` and `glass_highlight(p, panel)`. Remove the rectangular 108 pt gloss and extra top stroke. Use `sheen` on the brand tile. |
| `sidebar_footer` ~771, `sidebar_hints` ~1341, `nav_item` ~1371 | Keep the footer status legible and shortcut hints neutral. Use one lime-tinted selection at 10% with a 1 pt edge at 48%. Remove the expanded halo and vertical bar. Keep the shortcut keycaps and add `focus_ring`. |
| `topbar` ~837, `device_pill` ~1415, `palette_hint` ~1447 | Match the central panel's 26 pt left inset. Keep the 44 pt icon, drop its expanded halo and use `sheen` in place of half-height fills. Keep search and idle API status neutral. Preserve drag regions and status text. |
| `window_control` ~1748, `topbar_icon_button` ~1773 | Keep hit areas and focus visible. Reserve red for the close hover or pressed state. |
| `toasts` ~1236 | Use a neutral 16 pt surface, `BORDER`, and a tinted status glyph. Fade shadow, fill, text and glyph together. Keep the existing bottom-center anchor. |
| `live_overlay` ~1581, `metric_row` ~1737 | The baseline live captures show the panel covering controls and the curve canvas. Reserve space in the existing viewport or fit a compact strip beneath the top bar. Keep score, grade, trend, XP, all five metrics and tracking error. Use aqua bars and reserve grade color for the grade. |
| `sheet_frame` ~1504, `overlay_gloss` ~1514, `modal` ~1536 | Use a 24 pt sheet, `BORDER`, fill `(20, 23, 38, 249)` and a single shared highlight. Remove the segmented rim and separate corner glint. Keep the backdrop, focus and dismissal behavior. |
| `connect_modal` ~1026, `result_modal` ~1143 | Keep one clear Connect action per device row. Match the result breakdown to history with aqua bars and retain the grade badge, badges earned, XP and all actions. |

## Verification

Compare the 12 baseline views with new renders at 1800 x 1125. Also check the minimum 1180 x 760 logical window, long names, a live target at the top of the chart, keyboard focus, disconnected previews and disabled controls. The app owner runs the screenshot harness. This pass used existing screenshots, source review, a color-compositing estimate and Cargo checks.
