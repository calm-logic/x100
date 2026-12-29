import { ImageManipulator, SaveFormat } from 'expo-image-manipulator';
import * as ImagePicker from 'expo-image-picker';
import { fitted, PHOTO_TYPE, sentName } from './image';

export const MOST_PHOTOS = 8;
const QUALITY = 0.8;

export type Photo = { id: string; name: string; base64: string; uri: string };
export type Picked = { photos: Photo[]; problem: string | null };
export type Source = 'library' | 'camera';

const NONE: Picked = { photos: [], problem: null };

async function shrunk({ uri, fileName }: ImagePicker.ImagePickerAsset): Promise<Photo> {
  const context = ImageManipulator.manipulate(uri);
  const whole = await context.renderAsync();
  const { width } = fitted(whole);
  const drawn = width === whole.width ? whole : await context.resize({ width }).renderAsync();
  const { base64 } = await drawn.saveAsync({ format: SaveFormat.JPEG, compress: QUALITY, base64: true });
  if (base64 === undefined) {
    throw new Error('no bytes');
  }
  const bare = base64.replace(/^data:[^,]*,/, '');
  const at = Date.now();
  return { id: `${at}:${uri}`, name: sentName(fileName, at), base64: bare, uri: `data:${PHOTO_TYPE};base64,${bare}` };
}

async function chosen(source: Source, room: number): Promise<ImagePicker.ImagePickerResult> {
  if (source === 'camera') {
    return ImagePicker.launchCameraAsync({ mediaTypes: ['images'], quality: 1 });
  }
  return ImagePicker.launchImageLibraryAsync({
    mediaTypes: ['images'],
    quality: 1,
    allowsMultipleSelection: true,
    orderedSelection: true,
    selectionLimit: room,
  });
}

export async function pickPhotos(source: Source, room: number): Promise<Picked> {
  if (source === 'camera' && !(await ImagePicker.requestCameraPermissionsAsync()).granted) {
    return { photos: [], problem: 'Allow the camera in the phone settings first.' };
  }
  const { assets } = await chosen(source, room);
  if (assets === null) {
    return NONE;
  }
  const photos: Photo[] = [];
  let unread = 0;
  for (const asset of assets.slice(0, room)) {
    try {
      photos.push(await shrunk(asset));
    } catch {
      unread++;
    }
  }
  return { photos, problem: unread === 0 ? null : unread === 1 ? 'A photo could not be opened.' : `${unread} photos could not be opened.` };
}
