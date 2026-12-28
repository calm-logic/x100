import type { LucideIcon } from 'lucide-react-native';
import { useTheme } from '../theme/ThemeProvider';
import { toneColor, type Tone } from './Text';

export function Icon({ of: Drawn, size = 20, tone = 'text' }: { of: LucideIcon; size?: number; tone?: Tone }) {
  const { color } = useTheme();
  return <Drawn size={size} color={toneColor(color, tone)} strokeWidth={1.9} />;
}
