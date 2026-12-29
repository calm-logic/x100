import { Text as Plain, type TextProps } from 'react-native';
import type { Palette } from '../theme/palette';
import { useTheme } from '../theme/ThemeProvider';
import type { TextKind } from '../theme/tokens';

export type Tone = 'text' | 'body' | 'muted' | 'dim' | 'live' | 'ask' | 'error' | 'link' | 'onPrimary';

export function toneColor(color: Palette, tone: Tone): string {
  return color[tone];
}

type Props = TextProps & { kind?: TextKind; tone?: Tone };

export function Text({ kind = 'body', tone = 'text', style, ...rest }: Props) {
  const theme = useTheme();
  return <Plain {...rest} style={[theme.text[kind], { color: toneColor(theme.color, tone) }, style]} />;
}
