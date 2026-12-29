import { Image } from 'react-native';
import Svg, { Path } from 'react-native-svg';
import { useTheme } from '../theme/ThemeProvider';
import { providerOf, type Provider } from '../format/provider';
import { OPENAI_PATH } from './openai';

const PICTURES: Partial<Record<Provider, number>> = {
  claude: require('../../assets/providers/claude.png'),
  antigravity: require('../../assets/providers/antigravity.png'),
};

export function ProviderLogo({ model, size = 16 }: { model: string | null; size?: number }) {
  const { color } = useTheme();
  const provider = providerOf(model);
  if (provider === 'openai') {
    return (
      <Svg width={size} height={size} viewBox="0 0 24 24">
        <Path d={OPENAI_PATH} fill={color.text} />
      </Svg>
    );
  }
  const picture = provider === null ? undefined : PICTURES[provider];
  return picture === undefined ? null : <Image source={picture} style={{ width: size, height: size }} accessibilityIgnoresInvertColors />;
}
