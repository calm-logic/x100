import type { Routes } from './routes';

export function projectOf(params: Routes[keyof Routes]): string | null {
  if (params === undefined) {
    return null;
  }
  if ('project' in params) {
    return params.project;
  }
  return 'id' in params ? params.id.split('/')[0] : null;
}
