import { CameraView, useCameraPermissions, type BarcodeScanningResult } from 'expo-camera';
import * as Device from 'expo-device';
import { useRef, useState, type ReactNode } from 'react';
import { ScrollView, StyleSheet, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { clock } from '../format/clock';
import { connectGateway } from '../gateway';
import { messageFor, type MessageKey } from '../pairing/messages';
import { limitName } from '../pairing/names';
import { PairingCodeError, parsePairingCode, type PairingOffer } from '../pairing/offer';
import { pairPhone, PairingFailure } from '../pairing/pair';
import type { DeviceRecord } from '../pairing/store';
import { deviceKeys } from '../platform/deviceKeys';
import { recordStore } from '../platform/recordStore';
import { themed } from '../theme/ThemeProvider';
import { space } from '../theme/tokens';
import { Button } from '../ui/Button';
import { Field } from '../ui/Field';
import { Header } from '../ui/Header';
import { Screen } from '../ui/Screen';
import { Spinner } from '../ui/Spinner';
import { Text } from '../ui/Text';
import { Typing } from '../ui/Typing';

type Step = 'choose' | 'scan' | 'manual' | 'confirm' | 'pairing' | 'failed';

const MAY_DO = [
  'See projects, tasks, chats and changes',
  'Create projects by name or from a repository',
  'Send messages and answer questions',
  'Approve or deny held actions and merges',
  'Pause, stop and cancel work',
  'Update tasks and post comments',
];

function phoneName(): string {
  return limitName(Device.deviceName ?? Device.modelName ?? 'Android phone') || 'Android phone';
}

function Page({ title, onBack, children, foot }: { title: string; onBack?: () => void; children?: ReactNode; foot: ReactNode }) {
  const styles = useStyles();
  const { bottom } = useSafeAreaInsets();
  return (
    <Screen>
      {onBack === undefined ? <View style={styles.noBack} /> : <Header title="" onBack={onBack} />}
      <Typing>
        <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={styles.body}>
          <Text kind="heading" accessibilityRole="header">
            {title}
          </Text>
          {children}
        </ScrollView>
        <View style={[styles.foot, { paddingBottom: bottom + space.lg }]}>{foot}</View>
      </Typing>
    </Screen>
  );
}

export function PairScreen({ onPaired, notice }: { onPaired: (record: DeviceRecord) => void; notice: string | null }) {
  const styles = useStyles();
  const { bottom } = useSafeAreaInsets();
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

  const byHand = <Button label="Enter code by hand" onPress={() => setStep('manual')} />;
  const scan = <Button label="Scan code" look="filled" onPress={startScan} />;
  const start = () => setStep('choose');

  if (step === 'pairing') {
    return (
      <Screen>
        <View style={styles.center} accessibilityLabel="Pairing">
          <Spinner size={28} />
        </View>
      </Screen>
    );
  }

  if (step === 'scan' && permission?.granted !== true) {
    const canAsk = permission?.canAskAgain ?? false;
    return (
      <Page
        title="Camera is off"
        onBack={start}
        foot={
          <>
            {canAsk ? <Button label="Allow camera" look="filled" onPress={() => void requestPermission()} /> : null}
            {byHand}
          </>
        }
      />
    );
  }

  if (step === 'scan') {
    return (
      <Screen>
        <CameraView style={StyleSheet.absoluteFill} barcodeScannerSettings={{ barcodeTypes: ['qr'] }} onBarcodeScanned={onScanned} />
        <Header title="" onBack={start} />
        <View style={styles.center} />
        <View style={[styles.foot, { paddingBottom: bottom + space.lg }]}>{byHand}</View>
      </Screen>
    );
  }

  if (step === 'manual') {
    return (
      <Page
        title="Enter the code"
        onBack={start}
        foot={
          <>
            <Button label="Continue" look="filled" disabled={code.trim() === ''} onPress={() => readCode(code)} />
            <Button label="Scan code" onPress={startScan} />
          </>
        }
      >
        <Field label="Pairing code" tall value={code} onChangeText={setCode} autoCapitalize="none" autoCorrect={false} autoFocus />
      </Page>
    );
  }

  if (step === 'confirm' && offer !== null) {
    return (
      <Page
        title={offer.daemonName}
        onBack={start}
        foot={
          <>
            <Button label="Pair phone" look="filled" onPress={() => void pair(offer)} />
            <Button label="Cancel" onPress={start} />
          </>
        }
      >
        <View>
          <Text tone="muted">{offer.gateway}</Text>
          <Text tone="muted">{`Code expires at ${clock(offer.expiresAt)}`}</Text>
        </View>
        <View style={styles.may}>
          <Text kind="strong">This phone may</Text>
          {MAY_DO.map((line) => (
            <Text key={line} tone="body">
              {line}
            </Text>
          ))}
        </View>
      </Page>
    );
  }

  if (step === 'failed') {
    return (
      <Page
        title="Not paired"
        foot={
          <>
            {scan}
            {byHand}
          </>
        }
      >
        <Text tone="error">{message}</Text>
      </Page>
    );
  }

  return (
    <Page
      title="Pair this phone"
      foot={
        <>
          {scan}
          {byHand}
        </>
      }
    >
      {notice === null ? null : <Text tone="error">{notice}</Text>}
      <Text tone="muted">Show the pairing code on the desktop.</Text>
    </Page>
  );
}

const useStyles = themed(() =>
  StyleSheet.create({
    noBack: { height: 72 },
    body: { flexGrow: 1, padding: space.xl, gap: space.lg },
    foot: { gap: space.md, paddingHorizontal: space.xl, paddingTop: space.md },
    center: { flex: 1, alignItems: 'center', justifyContent: 'center' },
    may: { gap: space.sm },
  }),
);
