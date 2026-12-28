import { View } from 'react-native';
import { useTheme } from '../theme/ThemeProvider';
import { toneColor, type Tone } from './Text';

export function Dot({ tone, hollow = false, size = 8 }: { tone: Tone; hollow?: boolean; size?: number }) {
  const { color } = useTheme();
  const drawn = toneColor(color, tone);
  return <View style={{ width: size, height: size, borderRadius: size / 2, borderWidth: 1.5, borderColor: drawn, backgroundColor: hollow ? 'transparent' : drawn }} />;
}
