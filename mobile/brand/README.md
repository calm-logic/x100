# Brand kit: x100 mobile

The app uses the desktop app's look: its colours, its typefaces and its mark.

Mark: `mark.svg`, redrawn from `crates/x100-app/assets/x100.ico`. The icon, the splash picture, the notification icon and
the favicon in `assets/` are pictures of it.

Colour: black, white and greys, dark and light, following the phone unless Settings says otherwise. Blue is only for
links, yellow for what needs the builder, red for a failure, green for live work and added lines. The values are in
`src/theme/palette.ts` and nowhere else.

Type: the fonts in `assets/fonts`, with the monospace one only for code and commands. Sizes, spacing, radii and the
48-point touch target are in `src/theme/tokens.ts`. Settings has a larger text size.

Provider marks in `assets/providers` keep their own colours.
