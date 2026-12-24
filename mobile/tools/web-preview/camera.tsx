import { useState } from 'react';
import { Pressable, StyleSheet, Text, View } from 'react-native';
import { encodePairingCode } from '../../src/pairing/offer';
import { previewParam } from './query';

export type BarcodeScanningResult = { data: string };

type Permission = { granted: boolean; canAskAgain: boolean };

function randomBase64(bytes: number): string {
  const data = new Uint8Array(bytes);
  crypto.getRandomValues(data);
  return btoa(String.fromCharCode(...data));
}

function randomFingerprint(): string {
  const data = new Uint8Array(32);
  crypto.getRandomValues(data);
  return [...data].map((byte) => byte.toString(16).padStart(2, '0').toUpperCase()).join(':');
}

function freshCode(): string {
  const supplied = previewParam('code', '');
  if (supplied !== '') {
    return supplied;
  }
  return encodePairingCode({
    gateway: 'wss://127.0.0.1:8443',
    fingerprint256: randomFingerprint(),
    secret: randomBase64(32),
    expiresAt: Date.now() + 10 * 60 * 1000,
    daemonName: '[fixture] Stand-in desktop',
  });
}

export function useCameraPermissions(): [Permission | null, () => Promise<void>] {
  const [granted, setGranted] = useState(previewParam('camera', 'off') === 'on');
  const canAskAgain = previewParam('camera', 'off') !== 'denied';
  return [{ granted, canAskAgain }, async () => setGranted(true)];
}

export function CameraView({ onBarcodeScanned }: { style?: object; barcodeScannerSettings?: unknown; onBarcodeScanned?: (result: BarcodeScanningResult) => void }) {
  return (
    <View style={styles.frame}>
      <Text style={styles.note}>Camera stub: the preview has no camera.</Text>
      <Pressable accessibilityRole="button" accessibilityLabel="Simulate scan" onPress={() => onBarcodeScanned?.({ data: freshCode() })} style={styles.button}>
        <Text style={styles.label}>Simulate scan</Text>
      </Pressable>
    </View>
  );
}

const styles = StyleSheet.create({
  frame: { flex: 1, alignItems: 'center', justifyContent: 'center', gap: 16, backgroundColor: '#000000', padding: 24 },
  note: { color: '#FFFFFF', fontSize: 16 },
  button: { minHeight: 48, paddingHorizontal: 16, justifyContent: 'center', borderRadius: 12, backgroundColor: '#FFFFFF' },
  label: { color: '#141A17', fontSize: 16, fontWeight: '600' },
});
