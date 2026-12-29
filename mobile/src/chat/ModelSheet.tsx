import { StyleSheet, View } from 'react-native';
import { capital } from '../format/values';
import type { ChatOverview, ChatPick, Effort } from '../gateway/protocol';
import { space } from '../theme/tokens';
import { Choice } from '../ui/Choice';
import { Pills } from '../ui/Pills';
import { ProviderLogo } from '../ui/ProviderLogo';
import { Sheet } from '../ui/Sheet';
import { Text } from '../ui/Text';
import { Toggle } from '../ui/Toggle';
import { effortsFor, groupsOf, withEffort, withModel } from './picks';

type Props = { open: boolean; overview: ChatOverview; pick: ChatPick; onPick: (pick: ChatPick) => void; onClose: () => void };

export function ModelSheet({ open, overview, pick, onPick, onClose }: Props) {
  const efforts = effortsFor(overview, pick);
  const pills = [{ key: 'auto' as const, label: 'Auto' }, ...efforts.map((effort) => ({ key: effort, label: capital(effort) }))];
  return (
    <Sheet open={open} title="Model" onClose={onClose}>
      {efforts.length === 0 ? null : (
        <View style={styles.efforts}>
          <Text kind="smallStrong" tone="muted" style={styles.effort}>
            Effort
          </Text>
          <Pills<Effort | 'auto'>
            pills={pills}
            chosen={pick.effort ?? 'auto'}
            onChoose={(effort) => onPick(withEffort(pick, effort === 'auto' ? null : effort))}
          />
        </View>
      )}
      <Choice title="Auto" selected={pick.model === undefined} onPress={() => onPick(withModel(overview, pick, null))} />
      {groupsOf(overview.models).map((group) => (
        <View key={group.key}>
          <Text kind="smallStrong" tone="muted" style={styles.label}>
            {group.label}
          </Text>
          {group.models.map(({ model, label }) => (
            <Choice
              key={model}
              title={label}
              lead={<ProviderLogo model={model} size={18} />}
              selected={pick.model === model}
              onPress={() => onPick(withModel(overview, pick, model))}
            />
          ))}
        </View>
      ))}
      {pick.model === undefined ? null : (
        <Toggle title="Use for all agents" on={pick.fix_subagents === true} onChange={(on) => onPick({ ...pick, fix_subagents: on })} />
      )}
    </Sheet>
  );
}

const styles = StyleSheet.create({
  efforts: { marginHorizontal: -space.sm },
  effort: { paddingHorizontal: space.lg },
  label: { paddingHorizontal: space.sm, paddingTop: space.md, paddingBottom: space.xs },
});
