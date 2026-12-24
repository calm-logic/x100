import { requireNativeModule } from 'expo-modules-core';

export type NativeKeystore = {
  createKey(alias: string): Promise<{ publicKey: string; hardware: 'hardware' | 'software' }>;
  hasKey(alias: string): Promise<boolean>;
  deleteKey(alias: string): Promise<void>;
  sign(alias: string, messageBase64: string): Promise<string>;
};

export default requireNativeModule<NativeKeystore>('X100Keystore');
