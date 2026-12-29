import { ArrowUp, Camera, ChevronDown, Image, X } from 'lucide-react-native';
import { useState } from 'react';
import { StyleSheet, TextInput, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import type { ChatOverview, ChatPick } from '../gateway/protocol';
import { Tray } from '../photos/Tray';
import type { Photos } from '../photos/usePhotos';
import { themed, useTheme } from '../theme/ThemeProvider';
import { radius, space } from '../theme/tokens';
import { Icon } from '../ui/Icon';
import { ProviderLogo } from '../ui/ProviderLogo';
import { Tap } from '../ui/Tap';
import { Text } from '../ui/Text';
import { ModelSheet } from './ModelSheet';
import { pickLabel } from './picks';
import { MAX_MESSAGE_CHARS } from './send';

type Props = {
  draft: string;
  placeholder: string;
  canSend: boolean;
  problem: string | null;
  about?: { line: string; onDrop: (() => void) | null; onAnswer: (() => void) | null } | null;
  models?: { overview: ChatOverview; pick: ChatPick; onPick: (pick: ChatPick) => void } | null;
  photos?: Photos | null;
  onDraft: (draft: string) => void;
  onSend: () => void;
};

export function Composer({ draft, placeholder, canSend, problem, about = null, models = null, photos = null, onDraft, onSend }: Props) {
  const styles = useStyles();
  const { color } = useTheme();
  const { bottom } = useSafeAreaInsets();
  const [picking, setPicking] = useState(false);
  const ready = canSend && photos?.adding !== true && (draft.trim() !== '' || (photos?.list.length ?? 0) > 0);
  const addable = photos !== null && !photos.adding && !photos.full;
  const send = (
    <Tap label="Send" disabled={!ready} hitSlop={6} onPress={onSend} style={[styles.send, ready && styles.sendReady]}>
      <Icon of={ArrowUp} size={20} tone={ready ? 'onPrimary' : 'dim'} />
    </Tap>
  );
  return (
    <View style={[styles.outside, { paddingBottom: Math.max(bottom, space.sm) }]}>
      {problem === null ? null : (
        <Text kind="small" tone="error" accessibilityLiveRegion="polite" style={styles.problem}>
          {problem}
        </Text>
      )}
      <View style={styles.box}>
        {about === null ? null : (
          <View style={styles.about}>
            <Text kind="small" tone="muted" numberOfLines={1} style={styles.grow}>
              {about.line}
            </Text>
            {about.onAnswer === null ? null : (
              <Tap label="Answer it" hitSlop={10} onPress={about.onAnswer}>
                <Text kind="smallStrong">Answer it</Text>
              </Tap>
            )}
            {about.onDrop === null ? null : (
              <Tap label="Do not answer" hitSlop={10} onPress={about.onDrop} style={styles.dropAnswer}>
                <Icon of={X} size={14} tone="dim" />
              </Tap>
            )}
          </View>
        )}
        {photos === null ? null : <Tray photos={photos} />}
        <View style={styles.line}>
          <TextInput
            style={styles.input}
            value={draft}
            onChangeText={onDraft}
            multiline
            maxLength={MAX_MESSAGE_CHARS}
            placeholder={placeholder}
            placeholderTextColor={color.dim}
            accessibilityLabel={placeholder}
          />
          {photos === null ? send : null}
        </View>
        {photos === null ? null : (
          <View style={styles.controls}>
            <Tap label="Add photos" disabled={!addable} hitSlop={4} onPress={() => photos.add('library')} style={styles.add}>
              <Icon of={Image} tone={addable ? 'muted' : 'dim'} />
            </Tap>
            <Tap label="Take a photo" disabled={!addable} hitSlop={4} onPress={() => photos.add('camera')} style={styles.add}>
              <Icon of={Camera} tone={addable ? 'muted' : 'dim'} />
            </Tap>
            <View style={styles.grow}>
              {models === null ? null : (
                <Tap label="Change the model" onPress={() => setPicking(true)} style={styles.model}>
                  <ProviderLogo model={models.pick.model ?? null} size={15} />
                  <Text kind="smallStrong" tone="muted" numberOfLines={1} style={styles.modelName}>
                    {pickLabel(models.overview, models.pick)}
                  </Text>
                  <Icon of={ChevronDown} size={14} tone="dim" />
                </Tap>
              )}
            </View>
            {send}
          </View>
        )}
      </View>
      {models === null ? null : (
        <ModelSheet open={picking} overview={models.overview} pick={models.pick} onPick={models.onPick} onClose={() => setPicking(false)} />
      )}
    </View>
  );
}

const useStyles = themed(({ color, text }) =>
  StyleSheet.create({
    outside: { paddingHorizontal: space.md, paddingTop: space.xs, gap: space.xs },
    problem: { paddingHorizontal: space.sm },
    box: { borderRadius: 24, backgroundColor: color.raised, padding: space.sm },
    about: { flexDirection: 'row', alignItems: 'center', gap: space.sm, minHeight: 28, paddingHorizontal: space.sm, paddingTop: space.xs },
    dropAnswer: { width: 24, height: 24, alignItems: 'center', justifyContent: 'center', borderRadius: radius.pill },
    grow: { flex: 1 },
    line: { flexDirection: 'row', alignItems: 'flex-end' },
    input: { ...text.body, flex: 1, minHeight: 40, maxHeight: 160, paddingHorizontal: space.sm, paddingVertical: space.sm, color: color.text, textAlignVertical: 'top' },
    controls: { flexDirection: 'row', alignItems: 'center', gap: space.xs },
    add: { width: 40, height: 40, alignItems: 'center', justifyContent: 'center', borderRadius: radius.pill },
    modelName: { flexShrink: 1 },
    model: { flexDirection: 'row', alignItems: 'center', alignSelf: 'flex-start', gap: 6, maxWidth: '100%', height: 36, paddingHorizontal: space.sm, borderRadius: radius.pill },
    send: { width: 38, height: 38, alignItems: 'center', justifyContent: 'center', borderRadius: radius.pill, backgroundColor: color.selected },
    sendReady: { backgroundColor: color.primary },
  }),
);
