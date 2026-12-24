import { KEY_ALIAS, type DeviceKeys } from './keys';
import { loadRecord, type DeviceRecord, type RecordStore } from './store';

export async function restorePairing(records: RecordStore, keys: DeviceKeys): Promise<DeviceRecord | null> {
  const record = await loadRecord(records);
  if (record === null) {
    await records.remove();
    await keys.remove(KEY_ALIAS);
    return null;
  }
  if (!(await keys.exists(record.keyAlias))) {
    await records.remove();
    return null;
  }
  return record;
}
