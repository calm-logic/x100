export type KeyBacking = 'hardware' | 'software';

export type DeviceRecord = {
  gateway: string;
  fingerprint256: string;
  daemonName: string;
  phoneName: string;
  keyAlias: string;
  keyBacking: KeyBacking;
  publicKey: string;
  pairedAt: number;
};

export interface RecordStore {
  read(): Promise<string | null>;
  write(value: string): Promise<void>;
  remove(): Promise<void>;
}

const RECORD_KEYS: (keyof DeviceRecord)[] = [
  'gateway',
  'fingerprint256',
  'daemonName',
  'phoneName',
  'keyAlias',
  'keyBacking',
  'publicKey',
  'pairedAt',
];

function isRecord(value: unknown): value is DeviceRecord {
  if (typeof value !== 'object' || value === null) {
    return false;
  }
  const fields = value as Record<string, unknown>;
  const typed = RECORD_KEYS.every((key) => typeof fields[key] === (key === 'pairedAt' ? 'number' : 'string'));
  return typed && (fields.keyBacking === 'hardware' || fields.keyBacking === 'software');
}

export async function loadRecord(store: RecordStore): Promise<DeviceRecord | null> {
  const raw = await store.read();
  if (raw === null) {
    return null;
  }
  try {
    const parsed: unknown = JSON.parse(raw);
    return isRecord(parsed) ? parsed : null;
  } catch {
    return null;
  }
}

export async function saveRecord(store: RecordStore, record: DeviceRecord): Promise<void> {
  await store.write(JSON.stringify(record));
}
