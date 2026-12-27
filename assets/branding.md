# Dewpoint Branding

## Logo concept

**Liquid glass flame-droplet.** A macOS/visionOS-style squircle tile (superellipse, corner radius ~22.4% of the tile width, 4% transparent padding on every side) filled with a luminous glass gradient: acid lime `#C9F25A` top-left, flowing through mint to soft aqua `#5FE3D0` bottom-right. A frosted lime-hi inner glow pools in the top-left, a crisp white specular rim rides the top/left edge, and a soft teal inner shadow gives the bottom edge glass thickness. A gentle drop shadow sits inside the transparent padding.

Centered glyph: a bold flame-droplet in ink `#0D1105`, tip curled to the right, with a negative-space inner droplet cutout showing the glass beneath. Height ~51% of the icon, optically centered slightly above the middle. No text, letters, or extra sparkle: it stays legible down to 32 px.

Master files: `assets/icon.png` (1024x1024 RGBA) and `docs/icon-256.png` (256x256 RGBA).

## Palette

| Token | Hex | Use |
| --- | --- | --- |
| BG | `#07070E` | App background, dark surfaces |
| Ink | `#0D1105` | Glyph, dark marks on bright fills |
| Lime | `#C9F25A` | Primary accent, icon gradient start |
| Lime Hi | `#E4FF8E` | Highlight, hover/pressed glow, icon inner glow |
| Aqua | `#6FE7E0` | Secondary accent, icon gradient end |
| Violet | `#AE9BFF` | Tertiary accent, charts, tags |
| Pink | `#FF8DC7` | Alert/emphasis accent, charts, gradients |
| Text | `#F7F7FC` | Primary text on dark surfaces |
| Muted | `#A8A8C4` | Secondary text, labels, dividers |

Flame/fill pairs on `#07070E`: Lime, Aqua, Text for foreground; Ink only on light fills.

## Typography

| Role | Face | Files in `assets/fonts/` |
| --- | --- | --- |
| Headings | Inter SemiBold | `Inter-SemiBold.ttf` (pair with `Inter-Medium.ttf`) |
| Body | Inter Regular | `Inter-Regular.ttf` |
| Wordmark | Space Grotesk | `SpaceGrotesk-SemiBold.ttf`, `SpaceGrotesk-Bold.ttf`, `SpaceGrotesk-Medium.ttf` |
| Numerals | JetBrains Mono | `JetBrainsMono-Bold.ttf`, `JetBrainsMono-Medium.ttf` |

Wordmark: "Dewpoint" in Space Grotesk SemiBold/Bold, tight tracking. Use JetBrains Mono for live telemetry, temperatures, timers, scores and other figures that must not jitter.

## Icon usage

| Context | File | Size |
| --- | --- | --- |
| App icon / store / master | `assets/icon.png` | 1024x1024 RGBA |
| Docs, README, window icon | `docs/icon-256.png` | 256x256 RGBA |
| In-app small badge / tray | `docs/icon-256.png` or `assets/icon.png` downscaled | 32-64 px |

- Windows window icon: load `docs/icon-256.png` (or `assets/icon.png`) at 256 px; the OS/UI scales smaller sizes.
- The 4% transparent padding and soft drop shadow are baked in. Do not crop, re-pad, or re-mask the squircle.
- Clear space: keep a margin of at least 12.5% of the PNG width (128 px at 1024, 32 px at 256) on every side, measured from the PNG edge, clear of text, other logos and competing shapes.

## Do

- Use the supplied PNGs as-is; scale down with smooth filtering, never up.
- Place the icon on `#07070E` or any light/neutral surface; the transparent corners composite cleanly.
- Use Lime `#C9F25A` for primary actions and highlights, Aqua `#6FE7E0` for secondary accents.
- Keep the palette pairs: Ink glyph or dark text on Lime/Lime Hi/Text fills; light text on BG/dark surfaces.
- Keep the flame-droplet glyph unobstructed and in Ink `#0D1105`.

## Don't

- Don't add text, letters, badges, ribbons or stickers to the icon.
- Don't recolor, outline, flatten or replace the gradient, glyph or negative-space cutout.
- Don't stretch, rotate, crop the padding, or swap the squircle for a different corner mask.
- Don't add another drop shadow or glow outside the built-in one.
- Don't place the icon on busy photography or low-contrast gradients without a solid backing.
- Don't render Ink `#0D1105` directly on BG `#07070E` (contrast ~1.05:1); put it on a Lime/Text fill instead.
- Don't render the icon below 32 px.
