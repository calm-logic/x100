import { chmodSync } from 'node:fs';
import { hostname } from 'node:os';
import { createInterface } from 'node:readline';
import QRCode from 'qrcode';
import { encodePairingCode, NAME_MAX_UNITS } from '../../src/pairing/offer';
import { connectDaemon, DEFAULT_SOCKET, liveSource, type Daemon } from './daemon';
import { startStandin, type Standin } from './server';

const DEFAULT_HOST = '127.0.0.1';
const DEFAULT_PORT = 8443;
const WILDCARD_HOSTS = new Set(['0.0.0.0', '::']);
const FIXTURE_MODE = { tag: '[fixture]', daemonName: '[fixture] Stand-in desktop', state: '.standin/state.json' };
const LIVE_MODE = { tag: '[live]', daemonName: `x100 on ${hostname()}`.slice(0, NAME_MAX_UNITS), state: '.standin/live-state.json' };

type Mode = typeof FIXTURE_MODE;

function flagValue<T>(args: string[], flag: string, fallback: T): string | T {
  const index = args.indexOf(flag);
  if (index < 0) {
    return fallback;
  }
  const value = args[index + 1];
  if (value === undefined || value.startsWith('--')) {
    throw new Error(`${flag} needs a value`);
  }
  return value;
}

async function printPairing(standin: Standin, mode: Mode, qrFile: string | undefined): Promise<void> {
  const offer = standin.createPairing();
  const code = encodePairingCode({
    gateway: standin.url,
    fingerprint256: standin.fingerprint256,
    secret: offer.secret,
    expiresAt: offer.expires_at,
    daemonName: mode.daemonName,
  });
  console.log(await QRCode.toString(code, { type: 'terminal', small: true, errorCorrectionLevel: 'L' }));
  console.log(`${mode.tag} pairing code: ${code}`);
  console.log(`${mode.tag} expires: ${new Date(offer.expires_at).toISOString()} (2 minutes, one use)`);
  if (qrFile !== undefined) {
    await QRCode.toFile(qrFile, code, { errorCorrectionLevel: 'L', scale: 8 });
    chmodSync(qrFile, 0o600);
    console.log(`${mode.tag} QR image: ${qrFile}`);
  }
  console.log('press Enter for a new pairing secret, or type unpair to remove every paired device');
}

async function reportDaemon(daemon: Daemon, socketPath: string): Promise<void> {
  console.log(`[live] read-only bridge to x100d at ${socketPath}. Only projects.list is forwarded.`);
  try {
    const { build } = await daemon.welcome();
    const projects = await daemon.listProjects();
    console.log(`[live] x100d build ${build}, ${projects.length} project(s)`);
  } catch (error) {
    console.warn(`[live] x100d is not answering yet: ${error instanceof Error ? error.message : String(error)}`);
  }
}

async function main(): Promise<void> {
  const args = process.argv.slice(2);
  const live = args.includes('--live') || args.includes('--socket');
  const mode = live ? LIVE_MODE : FIXTURE_MODE;
  const host = flagValue(args, '--host', DEFAULT_HOST);
  const advertise = flagValue(args, '--advertise', undefined);
  const port = Number(flagValue(args, '--port', String(DEFAULT_PORT)));
  const statePath = flagValue(args, '--state', mode.state);
  const qrFile = flagValue(args, '--qr-file', undefined);
  if (WILDCARD_HOSTS.has(host) && advertise === undefined) {
    throw new Error(`--host ${host} also needs --advertise <address the phone can reach>`);
  }
  const socketPath = args.includes('--socket') ? flagValue(args, '--socket', DEFAULT_SOCKET) : DEFAULT_SOCKET;
  const daemon = live ? connectDaemon(socketPath) : null;
  const source = daemon === null ? undefined : liveSource(daemon, (message) => console.warn(`[live] ${message}`));
  const standin = await startStandin({ host, port, advertise, source, now: () => Date.now(), statePath });
  console.log(`${mode.tag} state file: ${statePath} (certificate and paired devices kept across restarts)`);
  if (daemon === null) {
    console.log('[fixture] x100 stand-in gateway. Not the daemon: fake projects only.');
  } else {
    await reportDaemon(daemon, socketPath);
  }
  console.log(`${mode.tag} address: ${standin.url}`);
  console.log(`${mode.tag} certificate SHA-256: ${standin.fingerprint256}`);
  await printPairing(standin, mode, qrFile);
  const lines = createInterface({ input: process.stdin });
  lines.on('line', (line) => {
    if (line.trim() === 'unpair') {
      console.log(`${mode.tag} unpaired ${standin.unpairAll()} device(s); open sessions closed`);
      return;
    }
    void printPairing(standin, mode, qrFile);
  });
  const stop = () => {
    lines.close();
    void standin.close().then(() => process.exit(0));
  };
  process.on('SIGINT', stop);
  process.on('SIGTERM', stop);
}

main().catch((error: unknown) => {
  console.error(error instanceof Error ? error.message : error);
  process.exit(1);
});
