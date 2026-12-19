import { requireNativeModule } from 'expo-modules-core';

export type NativeKeystore = {
  createKey(alias: string): Promise<{ publicKey: string; hardware: 'hardware' | 'software' }>;
  hasKey(alias: string): Promise<boolean>;
  deleteKey(alias: string): Promise<void>;
};

export default requireNativeModule<NativeKeystore>('X100Keystore');
