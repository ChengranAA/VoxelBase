# Studying Nothing's design language for VoxelBase

> **Historical reference.** This study was VoxelBase's starting point. The
> interface has since grown its own language — image first, tiers and
> density, dot fields with rhythm, our own motion — documented in
> [`language.md`](language.md), which supersedes this file wherever they
> differ (for example, panels now prefer outlines on the dot ground over
> frosted plates). Kept for the sources and the reasoning.

What we took from Nothing (the Phone / Nothing OS company) and how it maps
onto a 7T laminar segmentation tool. Design canvas: the "VoxelBase ·
Nothing-style redesign" artifact; tokens: [`tokens.json`](tokens.json)
(W3C DTCG — import into Figma Variables with Tokens Studio).

## Sources

- nothing.tech storefront CSS and markup (fonts, colour variables, type
  scale, component classes), read directly.
- Nothing, *Nothing OS Evolution* (Nothing OS 1.0 → 5.0), nothing.community.
- Adam Bates (Head of Design) on the Glyph Matrix, Design Milk, 2025.
- Adam Bates, Dezeen interview, February 2024.
- Bruno Viegas (Software Product Design Lead), Inverse, December 2023.

## What Nothing does

| Area | Observation | Source |
|---|---|---|
| Purpose | "Less distraction, more meaning": the Glyph gives ambient, glanceable cues so you stay present | Bates, Design Milk |
| Colour | Monochrome home screen so no app shouts for attention; OS 5.0 adds colour from the wallpaper on top of a monochrome base | Viegas; OS 5.0 post |
| Web palette | Greyscale ramp #F4F4F4 → #040404 (dark mode #181818 on #040404); accents red #C8102E, yellow #FFC700, navy #002F6C | storefront CSS `:root` |
| Type | Ndot (dot matrix) for product names, NType82 for headlines, Lettera Mono / Geist Mono uppercase for labels and buttons; OS 5.0 makes Geist the system typeface and uses dots "where it can define character rather than compromise readability" | CSS; OS 5.0 post |
| Material | OS 5.0 "software material": transparency with a subtle frosted effect, layering, "you can see what is in front and what is behind" | OS 5.0 post |
| Hierarchy | "Small differences in depth, contrast and colour are what move your eye" | OS 5.0 post |
| Widgets | Controls rather than decoration; "functional aesthetics" | OS 5.0 post; Viegas |
| Hardware | Transparent backs that show the components; retro-futurist; Teenage Engineering involvement | Bates, Dezeen |
| Controls | Small rectangular buttons (4–8 px radius), uppercase mono text with a `>` chevron, yellow for the single primary action; floating nav with 45 px backdrop blur; faint dot grid behind sections | storefront |

Nothing's own fonts (Ndot, NType82) are proprietary. We use open fonts of
the same kind: Geist and Geist Mono (which Nothing itself uses) and Doto
(an open dot-matrix face).

## How VoxelBase applies it

1. **Monochrome UI, colour = data.** All chrome is greyscale; the only
   colours on screen are the segmentation, QC scales and one signal.
2. **Ambient collaboration.** A 3×8 dot "glyph" in the header shows who is
   editing, recent sync activity and notes asking for you. Only notes
   addressed to you raise a toast.
3. **Dots with intent.** Doto for coordinates, intensities, brush size and
   counts; Geist for anything read as text; Geist Mono uppercase for labels.
4. **Frosted layers.** Panels are #181818 at 62% with a 24 px blur over the
   ink ground with a 24 px dot grid. Panels never sit on top of image data.
5. **Controls, not decoration.** Every card element is operable; numbers
   are edited where they are shown.
6. **Signals.** Yellow is the single primary action (Save). Red marks live
   states and "asked for you", always as a dot and never as text (red on
   ink is below 4.5:1).

## Status

Implemented in the GPUI shell (`crates/vb-app/src/bin/voxelbase/ui.rs`).
Panels use the canvas material exactly: over the uniform ink ground a
24 px blur changes nothing, so rgba(28,28,28,0.62) composites to #131313.
GPUI has no custom shaders or backdrop filters, so the quick ring, which
floats over images, gets a backdrop we compute ourselves
(`vb_app::backdrop`: the pane pixels blurred with σ = 24 px and tinted).
GPUI also has no letter-spacing; mono labels are laid out glyph by glyph
with 0.08 em gaps. Doto is embedded as a static bold instance with round
dots (ROND 100); crosshair, lasso path and open-note markers on the image
use the signal red.
