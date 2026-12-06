---
name: design
description: Rules for any user-facing page, app, dashboard or UI. Brand kit and voice first, minimal text, no container outlines, flat nesting, real data only, visual check.
version: 1
---

# Design

## Start

Load `brand-kit` and `brand-voice`, or read `brand/README.md` and `brand/voice.md` where they exist. Every color, size, radius and string comes from them. No one-off values on a screen.

## Text

One label per idea. Cut any label, subtext or helper line whose removal leaves the meaning intact.

- No eyebrow, title, subtitle, badge and caption on one thing.
- No narration of the UI ("Manage your settings below").
- A field has one visible label. No placeholder or helper that repeats it. A hint only for a real constraint.
- No caption under a chart or heading that already names it.

## Outlines

None on containers (cards, panels, sections, stat blocks, list items, inputs, buttons) unless asked.

- Group with space, alignment and `surface` one step off `bg`.
- Inputs are borderless filled surfaces (`field`). Controls are filled or plain text.
- The keyboard focus ring always shows, in `accent`.
- A hairline between rows only in a dense table where alignment alone is ambiguous.

## Nesting

Two levels at most: `bg`, then one `surface` or media frame. Prefer one: put headings, controls, lists and figures straight on `bg`.

- No card in a card. No single metric in its own tile.
- Before adding a wrapper, ask whether spacing and alignment already group the items.

## Hierarchy

- Tight gaps inside a group, at least 2x between groups.
- One grid, as few left edges as possible.
- Size steps, weight and `ink` against `muted` separate levels. No badges or highlight boxes for rank.
- `accent` only on the primary action, the active state and focus.
- Tabular numerals for live figures. Touch targets 44px or more. No overflow, clipping or overlap at desktop, narrow and mobile widths.

## Visuals

Pick the chart from the question:

- Over time: line.
- Ranking: sorted horizontal bars.
- Part of a whole, up to 4 parts: stacked or proportional bar. No pies.
- Progress against a target: bullet or diverging bar.
- Distribution or relationship: histogram, dot plot, scatter.
- Process or architecture: node-and-flow diagram.
- One number: the number with unit and context. No gauge, ring or sparkline.

No chart box, heavy grid, 3D, gradient or redundant legend. Label series directly. Focal series in `accent`, the rest neutral. Title is the takeaway, or the metric and unit.

No lorem, `TBD`, invented figures or testimonials, stock filler or empty sample charts. Use real or derived data. With none yet, omit the visual or show one plain empty state with the action that creates data.

## Example

Bad: a bordered card holding a shaded panel holding four outlined tiles, each with an eyebrow, a number, subtext and a fake sparkline.

Good: a heading, then one row of four borderless figures on `bg`, one label each.

## Before reporting

1. Tokens: colors, fonts, spacing, radii and logo match the kit in both modes.
2. Text: strings match the voice, nothing stacked.
3. No unrequested outline, no nesting past two levels.
4. No placeholder. Every visual answers a real question.
5. Screenshots, where the harness can render: desktop, mobile, dark mode, empty and interactive states. Look at them and fix every defect. Never take them from a cached pass. If capture is impossible, say so in the report.
