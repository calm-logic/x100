import { useEffect } from 'react';
import { AppState } from 'react-native';
import { useLinks, type Link } from '../link/context';
import { seenNow } from './news';
import { keepSeen } from './seen';

function WatchedLink({ link }: { link: Link }) {
  const { id } = link.computer;
  const { projects, current } = link.snapshot;
  const { value } = link.waiting;
  useEffect(() => {
    if (AppState.currentState === 'active' && current && projects !== null && value !== null) {
      keepSeen(id, seenNow(value, projects));
    }
  }, [id, current, projects, value]);
  return null;
}

export function Watched() {
  return useLinks().all.map((link) => <WatchedLink key={link.computer.id} link={link} />);
}
