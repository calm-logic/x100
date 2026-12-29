import { Paperclip, X } from 'lucide-react-native';
import { useEffect, useState } from 'react';
import { Image, Modal, Pressable, StyleSheet, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { useLink } from '../link/LinkProvider';
import { themed } from '../theme/ThemeProvider';
import { radius, space, touchTarget } from '../theme/tokens';
import type { Picture } from '../thread/blocks';
import { Icon } from '../ui/Icon';
import { Spinner } from '../ui/Spinner';
import { Tap } from '../ui/Tap';
import { Text } from '../ui/Text';
import { heldPicture } from './held';
import { readPicture } from './transfer';

type Loaded = { uri: string | null; failed: boolean };

function usePicture(project: string, { id, uri }: Picture): Loaded {
  const { client } = useLink();
  const known = uri ?? heldPicture(id);
  const [loaded, setLoaded] = useState<Loaded>({ uri: known, failed: false });
  useEffect(() => {
    if (known !== null || client === null) {
      return;
    }
    let live = true;
    const settle = (next: Loaded) => {
      if (live) {
        setLoaded(next);
      }
    };
    readPicture(client, project, id).then(
      (read) => settle({ uri: read, failed: false }),
      () => settle({ uri: null, failed: true }),
    );
    return () => {
      live = false;
    };
  }, [client, project, id, known]);
  return known === null ? loaded : { uri: known, failed: false };
}

function Whole({ uri, onClose }: { uri: string; onClose: () => void }) {
  const styles = useStyles();
  const { top } = useSafeAreaInsets();
  return (
    <Modal visible transparent statusBarTranslucent navigationBarTranslucent animationType="fade" onRequestClose={onClose}>
      <Pressable accessibilityRole="button" accessibilityLabel="Close the photo" onPress={onClose} style={styles.stage}>
        <Image source={{ uri }} resizeMode="contain" style={styles.whole} accessibilityLabel="Photo" />
        <View style={[styles.close, { top: top + space.sm }]}>
          <X size={22} color="#ffffff" strokeWidth={1.9} />
        </View>
      </Pressable>
    </Modal>
  );
}

function One({ project, picture }: { project: string; picture: Picture }) {
  const styles = useStyles();
  const [open, setOpen] = useState(false);
  const { uri, failed } = usePicture(project, picture);
  if (failed) {
    return (
      <View style={styles.file}>
        <Icon of={Paperclip} size={16} tone="dim" />
        <Text kind="small" tone="muted">
          Attached file
        </Text>
      </View>
    );
  }
  if (uri === null) {
    return (
      <View style={[styles.thumb, styles.waiting]}>
        <Spinner size={16} tone="muted" />
      </View>
    );
  }
  return (
    <>
      <Tap label="Open the photo" onPress={() => setOpen(true)} style={styles.thumb}>
        <Image source={{ uri }} resizeMode="cover" style={styles.fill} />
      </Tap>
      {open ? <Whole uri={uri} onClose={() => setOpen(false)} /> : null}
    </>
  );
}

export function Pictures({ project, pictures }: { project: string; pictures: Picture[] }) {
  const styles = useStyles();
  return (
    <View style={styles.all}>
      {pictures.map((picture) => (
        <One key={picture.id} project={project} picture={picture} />
      ))}
    </View>
  );
}

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    all: { flexDirection: 'row', flexWrap: 'wrap', justifyContent: 'flex-end', gap: space.xs },
    thumb: { width: 148, height: 148, borderRadius: radius.lg, overflow: 'hidden', backgroundColor: color.raised },
    waiting: { alignItems: 'center', justifyContent: 'center' },
    fill: { width: '100%', height: '100%' },
    file: { flexDirection: 'row', alignItems: 'center', gap: space.sm, minHeight: touchTarget, paddingHorizontal: space.lg, borderRadius: radius.lg, backgroundColor: color.raised },
    stage: { flex: 1, backgroundColor: '#000000' },
    whole: { flex: 1 },
    close: { position: 'absolute', right: space.md, width: 40, height: 40, alignItems: 'center', justifyContent: 'center', borderRadius: radius.pill, backgroundColor: 'rgba(0, 0, 0, 0.5)' },
  }),
);
