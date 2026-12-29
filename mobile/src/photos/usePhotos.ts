import { useState } from 'react';
import { useToast } from '../ui/Toast';
import { MOST_PHOTOS, pickPhotos, type Photo, type Source } from './pick';

export type Photos = {
  list: Photo[];
  adding: boolean;
  full: boolean;
  add: (source: Source) => void;
  drop: (id: string) => void;
  take: () => Photo[];
  giveBack: (photos: Photo[]) => void;
};

const unsent = new Map<string, Photo[]>();

export function usePhotos(project: string): Photos {
  const { fail } = useToast();
  const [list, setList] = useState<Photo[]>(() => unsent.get(project) ?? []);
  const [adding, setAdding] = useState(false);

  function change(next: (photos: Photo[]) => Photo[]) {
    const photos = next(unsent.get(project) ?? []);
    unsent.set(project, photos);
    setList(photos);
  }

  async function add(source: Source) {
    setAdding(true);
    try {
      const { photos, problem } = await pickPhotos(source, MOST_PHOTOS - list.length);
      change((held) => [...held, ...photos].slice(0, MOST_PHOTOS));
      if (problem !== null) {
        fail(problem);
      }
    } catch {
      fail(source === 'camera' ? 'The camera did not open.' : 'The photos did not open.');
    } finally {
      setAdding(false);
    }
  }

  return {
    list,
    adding,
    full: list.length >= MOST_PHOTOS,
    add: (source) => void add(source),
    drop: (id) => change((held) => held.filter((photo) => photo.id !== id)),
    take: () => {
      change(() => []);
      return list;
    },
    giveBack: (photos) => change((held) => [...photos, ...held].slice(0, MOST_PHOTOS)),
  };
}
