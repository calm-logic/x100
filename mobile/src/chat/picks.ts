import type { ChatOverview, ChatPick, Effort, OfferedModel } from '../gateway/protocol';
import { modelName } from '../format/provider';
import { capital } from '../format/values';

export type ModelGroup = { key: string; label: string; models: OfferedModel[] };

export function groupsOf(models: OfferedModel[]): ModelGroup[] {
  const groups = new Map<string, ModelGroup>();
  for (const model of models) {
    const group = groups.get(model.provider) ?? { key: model.provider, label: model.provider_label, models: [] };
    group.models.push(model);
    groups.set(model.provider, group);
  }
  return [...groups.values()];
}

export function effortsFor(overview: ChatOverview, pick: ChatPick): Effort[] {
  if (pick.model === undefined) {
    return overview.efforts;
  }
  return overview.models.find((offer) => offer.model === pick.model)?.efforts ?? overview.efforts;
}

export function withModel(overview: ChatOverview, pick: ChatPick, model: string | null): ChatPick {
  const { effort, fix_subagents } = pick;
  const next: ChatPick = model === null ? {} : { model, ...(fix_subagents === true ? { fix_subagents } : {}) };
  return effort !== undefined && effortsFor(overview, next).includes(effort) ? { ...next, effort } : next;
}

export function withEffort(pick: ChatPick, effort: Effort | null): ChatPick {
  const { effort: _, ...rest } = pick;
  return effort === null ? rest : { ...rest, effort };
}

export function pickLabel(overview: ChatOverview, pick: ChatPick): string {
  const model = pick.model === undefined ? 'Auto' : (overview.models.find((offer) => offer.model === pick.model)?.short_label ?? modelName(pick.model));
  return pick.effort === undefined ? model : `${model} ${capital(pick.effort)}`;
}
