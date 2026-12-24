import { getRandomBytes } from 'expo-crypto';
import { connect, type Endpoint, type GatewayClient } from './client';
import { tcpTlsDialer } from './rnTcpDialer';

export type { Endpoint, GatewayClient, Status } from './client';

export function connectGateway(endpoint: Endpoint): Promise<GatewayClient> {
  return connect(endpoint, { dial: tcpTlsDialer, random: getRandomBytes });
}
