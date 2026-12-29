export const space = { xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32 } as const;
export const radius = { sm: 8, md: 12, lg: 20, pill: 999 } as const;
export const touchTarget = 48;

export const font = {
  regular: 'Geist-Regular',
  medium: 'Geist-Medium',
  strong: 'Geist-SemiBold',
  mono: 'GeistMono-Regular',
} as const;

const KINDS = {
  small: { size: 13, line: 18, family: font.regular },
  smallStrong: { size: 13, line: 18, family: font.medium },
  row: { size: 15, line: 20, family: font.medium },
  body: { size: 16, line: 23, family: font.regular },
  strong: { size: 16, line: 23, family: font.strong },
  title: { size: 18, line: 23, family: font.strong },
  heading: { size: 28, line: 34, family: font.strong },
  code: { size: 13, line: 19, family: font.mono },
} as const;

export type TextKind = keyof typeof KINDS;
export type TextStyles = Record<TextKind, { fontFamily: string; fontSize: number; lineHeight: number }>;

export function textStyles(scale: number): TextStyles {
  const kinds = Object.keys(KINDS) as TextKind[];
  const sized = kinds.map((kind) => {
    const { size, line, family } = KINDS[kind];
    return [kind, { fontFamily: family, fontSize: size * scale, lineHeight: Math.round(line * scale) }];
  });
  return Object.fromEntries(sized) as TextStyles;
}
