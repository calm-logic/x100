import { X } from 'lucide-react-native';
import { Image, ScrollView, StyleSheet, View } from 'react-native';
import { themed } from '../theme/ThemeProvider';
import { radius, space } from '../theme/tokens';
import { Icon } from '../ui/Icon';
import { Spinner } from '../ui/Spinner';
import { Tap } from '../ui/Tap';
import type { Photos } from './usePhotos';

export function Tray({ photos }: { photos: Photos }) {
  const styles = useStyles();
  if (photos.list.length === 0 && !photos.adding) {
    return null;
  }
  return (
    <ScrollView horizontal showsHorizontalScrollIndicator={false} keyboardShouldPersistTaps="handled" contentContainerStyle={styles.row}>
      {photos.list.map(({ id, uri }, index) => (
        <View key={id} style={styles.photo}>
          <Image source={{ uri }} style={styles.image} accessibilityLabel={`Photo ${index + 1}`} />
          <Tap label={`Remove photo ${index + 1}`} hitSlop={10} onPress={() => photos.drop(id)} style={styles.drop}>
            <Icon of={X} size={13} />
          </Tap>
        </View>
      ))}
      {photos.adding ? (
        <View style={[styles.image, styles.waiting]}>
          <Spinner size={16} tone="muted" />
        </View>
      ) : null}
    </ScrollView>
  );
}

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    row: { gap: space.sm, padding: space.xs },
    photo: { width: 64, height: 64 },
    image: { width: 64, height: 64, borderRadius: radius.md, backgroundColor: color.selected },
    waiting: { alignItems: 'center', justifyContent: 'center' },
    drop: { position: 'absolute', top: 3, right: 3, width: 22, height: 22, alignItems: 'center', justifyContent: 'center', borderRadius: radius.pill, backgroundColor: color.raised },
  }),
);
