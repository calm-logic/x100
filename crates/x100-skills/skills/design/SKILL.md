---
name: design
description: Rules for any user-facing page, app, dashboard or UI. Brand kit and voice first, as little UI and text as the task needs, no container outlines, flat nesting, steady layout, real data only, visual check.
version: 2
---

# Design

## Start

Load `brand-kit` and `brand-voice`, or read `brand/README.md` and `brand/voice.md` where they exist. Every color, size, radius and string comes from them. No one-off values on a screen.

## Text

Cut every word the user can act without. Each fact shows once per page.

- One label per idea. No eyebrow, subtitle or caption beside a title that already names the thing.
- No narration of the UI ("Manage your settings below").
- An input has one visible label. The only line under it is an error. A limit someone must know before typing goes in the label: "Password, 8 characters or more".
- A helpful but secondary explanation goes in a tooltip that keyboard and touch can open too.
- The user's words, one term per concept on every surface. Nothing from the code.
- No all caps, no zero-padded numbering ("01").
- Never join words with a separator (`word · word`, `a | b`). Give each its own place in the layout.

## Less

- Delete data the user cannot act on: needless counts, timestamps, metric tiles, share bars.
- A badge only for an exception the user must notice, never for the normal case or plain metadata.
- Color only for meaning. No glow, gradient, pulsing dot or decorative icon.
- An icon matches its meaning. Never a sparkle. An icon alone has an accessible name.
- Hide a section that does not apply. An empty state only where the user can add the data, with the action that does.

## Outlines

None on containers (cards, panels, sections, stat blocks, list items, inputs, buttons) unless asked.

- Group with space, alignment and `surface` one step off `bg`.
- Inputs are borderless filled surfaces (`field`). Controls are filled or plain text.
- The keyboard focus ring always shows, in `accent`.
- A hairline between rows only in a dense table where alignment alone is ambiguous.
- Never a colored edge as an accent.

## Nesting

Two levels at most: `bg`, then one `surface` or media frame. Prefer one: put headings, controls, lists and figures straight on `bg`.

- No card in a card. No single metric in its own tile.
- Before adding a wrapper, ask whether spacing and alignment already group the items.

## Layout

- One dominant element per view, its visual anchor, and one filled primary button. Simple is not bland.
- Main content above the fold on a 14-inch laptop.
- Tight gaps inside a group, at least 2x between groups. A control sits next to what it changes.
- One grid, as few left edges as possible. Sibling controls are the same size.
- The shared page container on every page. Use its width before wrapping or truncating.
- Nothing shifts: reserve space for loading, hover and selected states. Selection never changes font weight.
- Size steps, weight and `ink` against `muted` separate levels. No highlight boxes for rank.
- `accent` only on the primary action, the active state and focus.
- Tabular numerals for live figures. Touch targets 44px or more. No overflow, clipping or overlap at desktop, narrow and mobile widths.

## Behavior

- The whole row is clickable, and shows it before hover.
- Summary first. Long lists stop at a cap with "Show more".
- One skeleton in the shape of the final layout. No chain of skeletons, no empty state while loading.
- Never a modal over a modal.
- On the web, tabs and filters live in the URL.

## Consistency

- Reuse the component that exists. A change to one page goes to all its siblings.
- Logos instead of names for brands and integrations, where they are well known.
- Monospace only for literal machine text: code, commands, ids. Never for menu options.
- Removed UI takes its code with it.

## Visuals

Pick the chart from the question:

- Over time: line.
- Ranking: sorted horizontal bars.
- Part of a whole, up to 4 parts: stacked or proportional bar. No pies.
- Progress against a target: bullet or diverging bar.
- Distribution or relationship: histogram, dot plot, scatter.
- Process or architecture: node-and-flow diagram.
- One number: the number with unit and context. No gauge, ring or sparkline.

Straight lines, square marks, isolated points always visible. No chart box, heavy grid, 3D, gradient or redundant legend. Label series directly. Focal series in `accent`, the rest neutral. Title is the takeaway, or the metric and unit.

No lorem, `TBD`, invented figures or testimonials, stock filler or empty sample charts. Use real or derived data. With none yet, omit the visual.

## Example

Bad: a bordered card holding a shaded panel holding four outlined tiles, each with an eyebrow, a number, subtext and a fake sparkline.

Good: a heading, then one row of four borderless figures on `bg`, one label each.

## Redesigns

Before a large redesign of screens people already use, draw about three structurally different options, in the connected design tool if there is one, and have the user choose. A new build does not wait: pick the best one.

## Before reporting

Look at your own screen as a critic and delete more. Then check:

1. Tokens: colors, fonts, spacing, radii and logo match the kit in both modes.
2. Text: strings match the voice, nothing stacked, no fact twice.
3. No unrequested outline, no nesting past two levels, no layout shift.
4. No placeholder. Every visual answers a real question.
5. Screenshots, where the harness can render: desktop, mobile, dark mode, empty and interactive states. Look at them and fix every defect. Never take them from a cached pass. If capture is impossible, say so in the report.
