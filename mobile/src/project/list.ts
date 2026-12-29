import type { Project } from '../gateway/protocol';

function latest(project: Project): number {
  return project.last?.at ?? 0;
}

function matches(project: Project & { computer?: string | null }, words: string[]): boolean {
  const text = `${project.name} ${project.last?.text ?? ''} ${project.computer ?? ''}`.toLowerCase();
  return words.every((word) => text.includes(word));
}

export function sortedProjects<P extends Project>(projects: P[], query: string, archived: boolean): P[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  return projects
    .filter((project) => project.archived === archived && matches(project, words))
    .sort((a, b) => Number((b.waiting ?? 0) > 0) - Number((a.waiting ?? 0) > 0) || latest(b) - latest(a) || a.name.localeCompare(b.name));
}

export function waitingCount(projects: Project[] | null): number {
  return (projects ?? []).filter((project) => !project.archived).reduce((sum, project) => sum + (project.waiting ?? 0), 0);
}

export type Repository = { provider: 'github' | 'gitlab' | null; owner: string; repo: string };

const PART = /^[A-Za-z0-9._-]+$/;
const HOST = /^(?:https?:\/\/|ssh:\/\/)?(?:git@)?(?:www\.)?(github|gitlab)\.com[/:]/i;

export function readRepository(text: string): Repository | null {
  const address = text.trim();
  const host = HOST.exec(address)?.[1].toLowerCase();
  const path = address
    .replace(HOST, '')
    .replace(/\/$/, '')
    .replace(/\.git$/, '');
  const parts = path.split('/');
  const repo = parts.pop();
  if (repo === undefined || parts.length === 0 || ![...parts, repo].every((part) => PART.test(part) && part !== '.' && part !== '..')) {
    return null;
  }
  return { provider: host === 'github' || host === 'gitlab' ? host : null, owner: parts.join('/'), repo };
}
