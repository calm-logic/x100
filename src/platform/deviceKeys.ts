import { base64 } from '@scure/base';
import NativeKeystore from '../../modules/x100-keystore';
import type { DeviceKeys } from '../pairing/keys';

export const deviceKeys: DeviceKeys = {
  create: async (alias) => {
    const created = await NativeKeystore.createKey(alias);
    return { publicKey: created.publicKey, hardware: created.hardware };
  },
  exists: (alias) => NativeKeystore.hasKey(alias),
  remove: (alias) => NativeKeystore.deleteKey(alias),
  sign: async (alias, message) => base64.decode(await NativeKeystore.sign(alias, base64.encode(message))),
};
