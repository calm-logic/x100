export const color = {
  bg: '#F6F8F7',
  surface: '#FFFFFF',
  field: '#EDF1EF',
  ink: '#141A17',
  muted: '#56605B',
  accent: '#26302B',
  accentInk: '#FFFFFF',
  danger: '#B42318',
} as const;

export const space = { xs: 4, sm: 8, md: 16, lg: 24, xl: 32 } as const;

export const radius = 12;

export const touchTarget = 48;

export const type = {
  small: { fontSize: 13, lineHeight: 18 },
  body: { fontSize: 16, lineHeight: 22 },
  title: { fontSize: 20, lineHeight: 26 },
  heading: { fontSize: 25, lineHeight: 31, fontWeight: '600' },
  display: { fontSize: 32, lineHeight: 38, fontWeight: '600' },
  strong: { fontSize: 16, lineHeight: 22, fontWeight: '600' },
} as const;
