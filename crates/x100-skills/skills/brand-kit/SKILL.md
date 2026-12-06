---
name: brand-kit
description: Find or create the project's brand kit (logo, palette, type) before any UI, page or visual work. Load first on every user-facing task.
version: 1
---

# Brand kit

Every visual choice comes from the kit. No kit yet: make one before any layout or style.

## Find

1. The repository: `brand/`, `assets/`, logos, favicons, theme or token files.
2. The prompt and attachments: logo, colors, fonts, images, a linked site.
3. Partial identity (a logo, one color, a typeface): build the rest around it. Never replace what exists.

Use an existing kit where it lives, otherwise `brand/` at the repository root. Provided logos and images are used as given.

## Create

The smallest kit that fits, best first:

1. Logotype or mark, palette, type pair.
2. Palette and type pair.
3. One anchor color and one typeface. Derive neutrals, inks and dark mode from the color.

No component takes a color the kit lacks.

## Ask or stand in

No assets given:

- Public or client-facing work (site, launch, deliverable, rebrand): ask once for a logo, colors or a reference site, or whether a stand-in is fine. If no one can answer, stand in.
- Anything else (internal tool, prototype, autonomous run): do not ask. Write a stand-in, set `Status: stand-in`, report it in one line.

## Files

- `brand/README.md`: status (`provided` or `stand-in`), logo rules, color tokens light and dark, type scale, spacing, radius, imagery.
- `brand/logo.svg` in `currentColor`, plus light and dark forms if one is not enough.
- `brand/tokens.css`, or the stack's own token file: semantic variables, 1:1 with the README.

Starters are in `templates/`. In a plan, one node writes `brand/` first and every other node only reads it.

## Rules

Color:

- 90 to 95% neutral, tinted toward the brand hue. No pure black on pure white.
- Roles: `bg`, `surface`, `surface-raised`, `field`, `ink`, `muted`, `accent`, `accent-ink`, `ok`, `warn`, `danger`.
- One `accent`, from the logo or anchor color, for the primary action, selection and focus ring. Under 5% of a screen. No purple default, no multi-stop gradients.
- Contrast in both modes: body text 4.5:1 or more (7:1 on plain grounds), muted text 4.5:1, large text, icons and focus ring 3:1.

Dark mode:

- Same token names, own values. Never invert.
- Off-white on charcoal. Raise a surface by lightening it, not with a shadow or outline.
- Lift and calm the accent, then recheck contrast. The logo needs a dark form.

Type and geometry:

- One family, two at most, mono only for code and figures. Two weights.
- Steps of 1.25x or more, body 16px, lines of 55 to 65 characters, tabular numerals for changing figures.
- A 4px or 8px base with a fixed scale. One radius family, matched to the logo.
- Logo: keep clear space and a minimum size, never stretch or recolor it. One icon stroke weight. Third-party marks keep their colors and proportions.

## Example

Bad: `#4f46e5` in one component, `#2563eb` in another, radii of 10px and 18px, dark mode a color inversion.

Good: the README defines each role in light and dark, `tokens.css` mirrors it, one spacing scale and one radius family, and every component reads tokens only.
