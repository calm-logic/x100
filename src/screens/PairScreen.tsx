import { CameraView, useCameraPermissions, type BarcodeScanningResult } from 'expo-camera';
import * as Device from 'expo-device';
import { useRef, useState } from 'react';
import { ActivityIndicator, Pressable, ScrollView, StyleSheet, Text, TextInput, View } from 'react-native';
import { connectGateway } from '../gateway';
import { messageFor, type MessageKey } from '../pairing/messages';
import { limitName } from '../pairing/names';
import { PairingCodeError, parsePairingCode, type PairingOffer } from '../pairing/offer';
import { pairPhone, PairingFailure } from '../pairing/pair';
import type { DeviceRecord } from '../pairing/store';
import { deviceKeys } from '../platform/deviceKeys';
import { recordStore } from '../platform/recordStore';
import { color, radius, space, touchTarget, type } from '../theme/tokens';

type Step = 'choose' | 'scan' | 'manual' | 'confirm' | 'pairing' | 'failed';

const MAY_DO = [
  'See projects, tasks and chats',
  'Send messages and answer questions',
  'Approve or deny held actions and merges',
  'Pause, stop and cancel work',
  'Update tasks and post comments',
];

function phoneName(): string {
  return limitName(Device.deviceName ?? Device.modelName ?? 'Android phone') || 'Android phone';
}

function clock(epochMs: number): string {
  const at = new Date(epochMs);
  const pad = (value: number) => String(value).padStart(2, '0');
  return `${pad(at.getHours())}:${pad(at.getMinutes())}`;
}

function Button({ label, onPress, primary = false }: { label: string; onPress: () => void; primary?: boolean }) {
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      onPress={onPress}
      style={({ pressed }) => [styles.button, primary ? styles.primary : styles.plain, pressed && styles.pressed]}
    >
      <Text style={[type.strong, primary ? styles.primaryText : styles.plainText]}>{label}</Text>
    </Pressable>
  );
}

export function PairScreen({ onPaired }: { onPaired: (record: DeviceRecord) => void }) {
  const [step, setStep] = useState<Step>('choose');
  const [offer, setOffer] = useState<PairingOffer | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [code, setCode] = useState('');
  const [permission, requestPermission] = useCameraPermissions();
  const handled = useRef(false);

  function fail(key: MessageKey) {
    setMessage(messageFor(key));
    setStep('failed');
  }

  function readCode(raw: string) {
    try {
      setOffer(parsePairingCode(raw, Date.now()));
      setMessage(null);
      setStep('confirm');
    } catch (error) {
      if (error instanceof PairingCodeError) {
        fail(error.problem);
        return;
      }
      throw error;
    }
  }

  function onScanned(result: BarcodeScanningResult) {
    if (handled.current) {
      return;
    }
    handled.current = true;
    readCode(result.data);
  }

  function startScan() {
    handled.current = false;
    setStep('scan');
  }

  async function pair(target: PairingOffer) {
    setStep('pairing');
    try {
      const record = await pairPhone(target, phoneName(), {
        keys: deviceKeys,
        records: recordStore,
        connect: connectGateway,
        now: Date.now,
      });
      onPaired(record);
    } catch (error) {
      fail(error instanceof PairingFailure ? error.kind : 'failed');
    }
  }

  if (step === 'pairing') {
    return (
      <View style={styles.center}>
        <ActivityIndicator color={color.accent} />
      </View>
    );
  }

  if (step === 'scan') {
    if (permission === null || !permission.granted) {
      return cameraOff();
    }
    return (
      <View style={styles.scanner}>
        <CameraView style={StyleSheet.absoluteFill} barcodeScannerSettings={{ barcodeTypes: ['qr'] }} onBarcodeScanned={onScanned} />
        <View style={styles.scannerFooter}>
          <Button label="Enter code by hand" onPress={() => setStep('manual')} />
        </View>
      </View>
    );
  }

  if (step === 'manual') {
    return (
      <ScrollView contentContainerStyle={styles.body}>
        <Text style={[styles.heading, type.heading]}>Enter the code</Text>
        <Text style={styles.label}>Pairing code</Text>
        <TextInput
          style={styles.field}
          value={code}
          onChangeText={setCode}
          autoCapitalize="none"
          autoCorrect={false}
          multiline
          accessibilityLabel="Pairing code"
        />
        <Button label="Continue" primary onPress={() => readCode(code)} />
        <Button label="Scan code" onPress={startScan} />
      </ScrollView>
    );
  }

  if (step === 'confirm' && offer !== null) {
    return (
      <ScrollView contentContainerStyle={styles.body}>
        <Text style={[styles.heading, type.heading]}>{offer.daemonName}</Text>
        <Text style={styles.muted}>{offer.gateway}</Text>
        <Text style={styles.muted}>Code expires at {clock(offer.expiresAt)}</Text>
        <Text style={styles.label}>This phone may</Text>
        {MAY_DO.map((line) => (
          <Text key={line} style={styles.item}>
            {line}
          </Text>
        ))}
        <Button label="Pair phone" primary onPress={() => void pair(offer)} />
        <Button label="Cancel" onPress={() => setStep('choose')} />
      </ScrollView>
    );
  }

  if (step === 'failed') {
    return (
      <View style={styles.body}>
        <Text style={[styles.heading, type.heading]}>Not paired</Text>
        <Text style={styles.error}>{message}</Text>
        <Button label="Scan code" primary onPress={startScan} />
        <Button label="Enter code by hand" onPress={() => setStep('manual')} />
      </View>
    );
  }

  return (
    <View style={styles.body}>
      <Text style={[styles.heading, type.heading]}>Pair this phone</Text>
      <Text style={styles.muted}>Show the pairing code on the desktop.</Text>
      <Button label="Scan code" primary onPress={startScan} />
      <Button label="Enter code by hand" onPress={() => setStep('manual')} />
    </View>
  );

  function cameraOff() {
    const canAsk = permission?.canAskAgain ?? false;
    return (
      <View style={styles.body}>
        <Text style={[styles.heading, type.heading]}>Camera is off</Text>
        {canAsk ? <Button label="Allow camera" primary onPress={() => void requestPermission()} /> : null}
        <Button label="Enter code by hand" onPress={() => setStep('manual')} />
      </View>
    );
  }
}

const styles = StyleSheet.create({
  body: { flexGrow: 1, padding: space.lg, gap: space.md, backgroundColor: color.bg },
  center: { flex: 1, alignItems: 'center', justifyContent: 'center', backgroundColor: color.bg },
  scanner: { flex: 1, backgroundColor: color.ink },
  scannerFooter: { position: 'absolute', left: 0, right: 0, bottom: 0, padding: space.lg, backgroundColor: color.bg },
  heading: { color: color.ink },
  muted: { ...type.body, color: color.muted },
  label: { ...type.strong, color: color.ink },
  item: { ...type.body, color: color.ink },
  error: { ...type.body, color: color.danger },
  field: {
    ...type.body,
    minHeight: touchTarget * 2,
    padding: space.md,
    borderRadius: radius,
    backgroundColor: color.field,
    color: color.ink,
    textAlignVertical: 'top',
  },
  button: {
    minHeight: touchTarget,
    borderRadius: radius,
    alignItems: 'center',
    justifyContent: 'center',
    paddingHorizontal: space.md,
  },
  primary: { backgroundColor: color.accent },
  primaryText: { color: color.accentInk },
  plain: { backgroundColor: 'transparent' },
  plainText: { color: color.accent },
  pressed: { opacity: 0.7 },
});
