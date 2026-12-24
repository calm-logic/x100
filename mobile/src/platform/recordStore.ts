import * as SecureStore from 'expo-secure-store';
import type { RecordStore } from '../pairing/store';

const RECORD_NAME = 'x100.device.record';

export const recordStore: RecordStore = {
  read: () => SecureStore.getItemAsync(RECORD_NAME),
  write: (value) => SecureStore.setItemAsync(RECORD_NAME, value),
  remove: () => SecureStore.deleteItemAsync(RECORD_NAME),
};
