import { KEY_ALIAS, type DeviceKeys } from './keys';
import type { RecordStore } from './store';

export async function forgetPairing(records: RecordStore, keys: DeviceKeys): Promise<void> {
  await records.remove();
  await keys.remove(KEY_ALIAS);
}
