const path = require('node:path');
const { getDefaultConfig } = require('expo/metro-config');

const config = getDefaultConfig(__dirname);
const stubDir = path.join(__dirname, 'tools', 'web-preview');
const PACKAGE_STUBS = {
  'expo-camera': 'camera.tsx',
  'expo-secure-store': 'secureStore.ts',
  'expo-device': 'device.ts',
  'react-native-tcp-socket': 'tcpSocket.ts',
};
const MODULE_STUBS = [
  [(name) => name.endsWith('x100-keystore'), 'nativeKeystore.ts'],
  [(name) => name === '../gateway', 'gateway.ts'],
];
const resolveDefault = config.resolver.resolveRequest;

config.resolver.resolveRequest = (context, moduleName, platform) => {
  if (platform === 'web') {
    if (Object.hasOwn(PACKAGE_STUBS, moduleName)) {
      return { type: 'sourceFile', filePath: path.join(stubDir, PACKAGE_STUBS[moduleName]) };
    }
    const match = MODULE_STUBS.find(([matches]) => matches(moduleName));
    if (match) {
      return { type: 'sourceFile', filePath: path.join(stubDir, match[1]) };
    }
  }
  return resolveDefault
    ? resolveDefault(context, moduleName, platform)
    : context.resolveRequest(context, moduleName, platform);
};

module.exports = config;
