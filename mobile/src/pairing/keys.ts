import type { KeyBacking } from './store';

export const KEY_ALIAS = 'x100.device.key';

export type CreatedKey = { publicKey: string; hardware: KeyBacking };

export interface DeviceKeys {
  create(alias: string): Promise<CreatedKey>;
  exists(alias: string): Promise<boolean>;
  remove(alias: string): Promise<void>;
  sign(alias: string, message: Uint8Array): Promise<Uint8Array>;
}
