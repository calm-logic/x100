import { useEffect, useState } from 'react';
import type { GatewayClient } from '../gateway/client';
import { ChatFeed, type ChatState } from './feed';

export function useChat(project: string, client: GatewayClient | null) {
  const [chat, setChat] = useState<ChatState>({ rows: null, problem: null });
  const [feed] = useState(() => new ChatFeed(project, setChat));
  useEffect(() => {
    feed.follow(client);
    return () => feed.stop();
  }, [feed, client]);
  return { chat, reload: () => feed.follow(client) };
}
