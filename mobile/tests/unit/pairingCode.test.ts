import assert from 'node:assert/strict';
import { randomBytes } from 'node:crypto';
import { describe, it } from 'node:test';
import { base64 } from '@scure/base';
import { encodePairingCode, parsePairingCode, PairingCodeError, type PairingCodeProblem } from '../../src/pairing/offer';

const NOW = 1_800_000_000_000;
const FINGERPRINT = Array.from({ length: 32 }, (_, index) => index.toString(16).padStart(2, '0').toUpperCase()).join(':');
const SECRET = base64.encode(randomBytes(32));

function offer(overrides: Partial<{ gateway: string; fingerprint256: string; secret: string; expiresAt: number; daemonName: string }> = {}) {
  return {
    gateway: 'wss://100.64.0.7:8443',
    fingerprint256: FINGERPRINT,
    secret: SECRET,
    expiresAt: NOW + 120_000,
    daemonName: "Anna's desktop",
    ...overrides,
  };
}

function problemOf(text: string): PairingCodeProblem {
  try {
    parsePairingCode(text, NOW);
  } catch (error) {
    assert.ok(error instanceof PairingCodeError, `expected a PairingCodeError, got ${String(error)}`);
    return error.problem;
  }
  assert.fail('expected the code to be refused');
}

describe('pairing code', () => {
  it('reads the gateway, fingerprint, secret, expiry and daemon name', () => {
    const parsed = parsePairingCode(encodePairingCode(offer()), NOW);
    assert.deepEqual(parsed, {
      gateway: 'wss://100.64.0.7:8443',
      host: '100.64.0.7',
      port: 8443,
      fingerprint256: FINGERPRINT,
      secret: SECRET,
      expiresAt: NOW + 120_000,
      daemonName: "Anna's desktop",
    });
  });

  it('ignores spaces around a code pasted by hand', () => {
    assert.equal(parsePairingCode(`  \n${encodePairingCode(offer())}\n `, NOW).port, 8443);
  });

  it('keeps a non-Latin name and emoji as they were sent', () => {
    const name = 'Анна 📱 Рабочий ноутбук';
    assert.equal(parsePairingCode(encodePairingCode(offer({ daemonName: name })), NOW).daemonName, name);
  });

  it('refuses a QR from another app', () => {
    assert.equal(problemOf('https://example.com/pair?gateway=wss%3A%2F%2Fx%3A1'), 'not_x100');
    assert.equal(problemOf('WIFI:T:WPA;S:home;P:secret;;'), 'not_x100');
  });

  it('refuses a secret cut short', () => {
    const cut = encodePairingCode(offer()).slice(0, -10);
    assert.equal(problemOf(cut.replace(/secret=[^&]*/, `secret=${encodeURIComponent(SECRET.slice(0, 20))}`)), 'incomplete');
  });

  it('refuses a secret that is not base64', () => {
    assert.equal(problemOf(encodePairingCode(offer({ secret: '!!!not-base64!!!' }))), 'malformed');
  });

  it('refuses an expired code', () => {
    assert.equal(problemOf(encodePairingCode(offer({ expiresAt: NOW }))), 'expired');
    assert.equal(problemOf(encodePairingCode(offer({ expiresAt: NOW - 1 }))), 'expired');
  });

  it('refuses a code with a missing field', () => {
    const full = encodePairingCode(offer());
    assert.equal(problemOf(full.replace(/&name=[^&]*/, '')), 'incomplete');
    assert.equal(problemOf(full.replace(/&fingerprint=[^&]*/, '')), 'incomplete');
  });

  it('refuses a field given twice', () => {
    assert.equal(problemOf(`${encodePairingCode(offer())}&secret=${encodeURIComponent(SECRET)}`), 'malformed');
  });

  it('refuses a gateway that is not wss with a port in range', () => {
    assert.equal(problemOf(encodePairingCode(offer({ gateway: 'ws://100.64.0.7:8443' }))), 'malformed');
    assert.equal(problemOf(encodePairingCode(offer({ gateway: 'wss://100.64.0.7:0' }))), 'malformed');
    assert.equal(problemOf(encodePairingCode(offer({ gateway: 'wss://100.64.0.7:70000' }))), 'malformed');
  });

  it('refuses a fingerprint that is not SHA-256', () => {
    assert.equal(problemOf(encodePairingCode(offer({ fingerprint256: 'AA:BB' }))), 'malformed');
  });

  it('refuses a broken percent escape', () => {
    assert.equal(problemOf(encodePairingCode(offer()).replace('name=', 'name=%ZZ')), 'malformed');
  });

  it('refuses a daemon name that is blank or too long', () => {
    assert.equal(problemOf(encodePairingCode(offer({ daemonName: '   ' }))), 'malformed');
    assert.equal(problemOf(encodePairingCode(offer({ daemonName: 'a'.repeat(101) }))), 'malformed');
  });
});
