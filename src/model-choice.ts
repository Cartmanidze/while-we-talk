import { connectionOf, connectionPhase, isApi, serviceIds, serviceName } from './provider-connection.ts';
import type { AppState, Phase, ProviderId, Settings } from './types';

/** Who answers. null: nobody, only transcription. */
export function chosenService(settings: Settings): ProviderId | null {
  return settings.onlyTranscription ? null : settings.provider;
}
/** The model saved for a service. It is known before the list of models comes. */
export function savedModel(settings: Settings, id: ProviderId): string | null {
  return (isApi(id) ? connectionOf(settings, id)?.model : settings[`${id}Model`]) ?? null;
}
/** The model that translates. null: the one that answers. */
export function translationModel(settings: Settings, id: ProviderId): string | null {
  return (isApi(id) ? connectionOf(settings, id)?.translationModel : settings[`${id}TranslationModel`]) ?? null;
}
/** The model a service answers with: the one its program holds, and before the first list the saved one. */
export function currentModel(state: AppState, id: ProviderId): string | null {
  return state.providers[id].selectedModel ?? savedModel(state.settings, id);
}
/** A label in the middle of a phrase. */
export function inSentence(label: string): string {
  return label.charAt(0).toLocaleLowerCase('ru') + label.slice(1);
}
/** «Claude Code: нужен вход»: the same words on the button, in the answer panel and in the summary. */
export function troubleLine(state: AppState, id: ProviderId): string {
  return `${serviceName(state.settings, id)}: ${inSentence(connectionPhase(id, state.providers[id]).label)}`;
}
/** A label or a reason as a sentence of its own: with a full stop, unless it has a mark at the end. */
export function asSentence(text: string): string {
  return /[.!?…]$/.test(text) ? text : `${text}.`;
}
export interface AnswerSetup { title: string; text: string; action: string }
/** What the answer panel says in place of an answer, and what its button does. null: an answer may be asked. */
export function answerSetup(state: AppState): AnswerSetup | null {
  const id = chosenService(state.settings);
  if (id === null) return { title: 'Модель не выбрана', text: 'Расшифровка работает и без неё', action: 'Выбрать модель' };
  const provider = state.providers[id];
  if (connectionPhase(id, provider).canAnswer) return null;
  return { title: troubleLine(state, id), text: provider.status || 'Расшифровка работает и без этого', action: 'Открыть модели' };
}
/** Why the summary cannot be asked for, as long as it is about the model. null: something else, or nothing. */
export function summarySetup(state: AppState): string | null {
  const setup = answerSetup(state);
  if (!setup) return null;
  return chosenService(state.settings) === null
    ? 'Сейчас выбрана только расшифровка. Для итога выбери модель.'
    : `${asSentence(setup.title)} Открой «Модели», чтобы подвести итог.`;
}
/** Why nobody and nothing can be chosen now, or null. */
export function choiceNotice(state: AppState): string | null {
  return state.busy || state.summaryBusy ? 'Модель можно сменить, когда закончится ответ' : null;
}
/** What the button beside the tabs says. `hint`: more about a service that does not answer. */
export function buttonLabel(state: AppState): { text: string; hint: string | null; retrying: boolean } {
  const id = chosenService(state.settings);
  if (id === null) return { text: 'Только расшифровка', hint: null, retrying: false };
  const provider = state.providers[id];
  const { label, canAnswer } = connectionPhase(id, provider);
  if (!canAnswer) return { text: troubleLine(state, id), hint: null, retrying: false };
  const modelId = currentModel(state, id);
  const model = provider.models.find(model => model.id === modelId)?.name ?? modelId;
  const retrying = provider.phase === 'unavailable';
  const name = serviceName(state.settings, id);
  return { text: model ? `${name} · ${model}` : name, hint: retrying ? label : null, retrying };
}

export type Row =
  | { kind: 'nobody'; key: string; selected: boolean; disabled: boolean }
  /** `gone`: chosen earlier, and the list of the service no longer has it. */
  | { kind: 'model'; key: string; id: ProviderId; modelId: string; name: string; selected: boolean; gone: boolean; disabled: boolean }
  /** A service that lacks something: one line, it opens the window on this service. */
  | { kind: 'service'; key: string; id: ProviderId; disabled: false }
  /** How many more models stand behind one key. The search brings them. */
  | { kind: 'more'; key: string; id: ProviderId; count: number; disabled: true }
  /** ChatGPT answers, and OpenAI asks to say whose subscription that spends. */
  | { kind: 'usage'; key: string; disabled: false }
  | { kind: 'setup'; key: string; disabled: false };
export interface Group { id: ProviderId; name: string; phase: Phase; label: string; rows: Row[] }
export interface ModelList { notice: string | null; search: boolean; nobody: Row | null; groups: Group[]; setup: Row; empty: boolean }
/** The models shown since the list opened, by service. */
export type Shown = Partial<Record<ProviderId, string[]>>;

/** Shown models stay in their places, new ones go after them, vanished ones leave. */
export function keepShown(state: AppState, shown: Shown): Shown {
  return Object.fromEntries(serviceIds(state.settings).map(id => {
    const { models } = state.providers[id];
    const saved = savedModel(state.settings, id);
    // No list of models in this run yet: the model chosen earlier may be chosen again.
    const listed = models.length ? models.map(model => model.id) : saved ? [saved] : [];
    const kept = (shown[id] ?? []).filter(model => listed.includes(model));
    return [id, [...kept, ...listed.filter(model => !kept.includes(model))]];
  }));
}

/** The states in which the models of a service may be chosen. In the others something is missing first. */
const withModels: Phase[] = ['working', 'checking', 'unavailable', 'model'];
/** With this many models one still looks through the list; with more there is a search. */
const WITHOUT_SEARCH = 12;
/** One key may bring hundreds of models. With more than this many only the chosen one is shown until something is typed. */
const MANY_MODELS = 20;
const plural = new Intl.PluralRules('ru');
export function moreModels(count: number): string {
  const form = plural.select(count);
  return `Ещё ${count} ${form === 'one' ? 'модель' : form === 'few' ? 'модели' : 'моделей'}: начни вводить название`;
}

/** The quick list. `saving`: a choice is being saved. `run` would drop a second one without a word, so the models wait. */
export function modelList(state: AppState, { shown, query, saving }: { shown: Shown; query: string; saving: boolean }): ModelList {
  const chosen = chosenService(state.settings);
  const notice = choiceNotice(state);
  const locked = notice !== null || saving;
  const order = keepShown(state, shown);
  const words = query.toLocaleLowerCase('ru').split(/\s+/).filter(Boolean);
  const fits = (text: string) => words.every(word => text.toLocaleLowerCase('ru').includes(word));

  function modelRows(id: ProviderId): Row[] {
    const provider = state.providers[id];
    const saved = savedModel(state.settings, id);
    const row = (modelId: string, name: string, gone = false): Row => ({
      kind: 'model', key: `${id}:${modelId}`, id, modelId, name, gone,
      selected: !gone && chosen === id && currentModel(state, id) === modelId,
      // The saved model is chosen without the program of the service. Another one is refused while the connection is changed.
      disabled: locked || gone || (provider.loading && modelId !== saved),
    });
    const listed = order[id]!;
    const rows = listed.map(modelId => row(modelId, provider.models.find(model => model.id === modelId)?.name ?? modelId));
    return saved && !listed.includes(saved) ? [row(saved, saved, true), ...rows] : rows;
  }
  /** Without a search hundreds of models would push the other services out of sight. */
  function few(id: ProviderId, rows: Row[]): Row[] {
    if (!isApi(id) || words.length || rows.length <= MANY_MODELS) return rows;
    const shown = rows.filter(row => row.kind === 'model' && row.modelId === currentModel(state, id));
    return [...shown, { kind: 'more', key: `${id}:more`, id, count: rows.length - shown.length, disabled: true }];
  }

  let models = 0;
  const groups = serviceIds(state.settings).map((id): Group => {
    const provider = state.providers[id];
    const name = serviceName(state.settings, id);
    const all = withModels.includes(provider.phase) ? modelRows(id) : [];
    models += all.filter(row => row.kind === 'model' && !row.gone).length;
    // The name of a model, and also the one its service knows it by: that one is in every manual.
    const rows = few(id, all.length ? all : [{ kind: 'service', key: id, id, disabled: false }])
      .filter(row => fits(row.kind === 'model' ? `${name} ${row.name} ${row.modelId}` : name));
    if (id === 'chatgpt' && chosen === id && all.length && rows.length) rows.push({ kind: 'usage', key: 'usage', disabled: false });
    return { id, name, phase: provider.phase, label: connectionPhase(id, provider).label, rows };
  }).filter(group => group.rows.length > 0);
  // The search is for models. Letters that happen to fit these words must not bring up the row that turns the answers off.
  const nobody: Row | null = words.length ? null : { kind: 'nobody', key: 'nobody', selected: chosen === null, disabled: locked };
  return {
    notice,
    // The field stays while it has text: a list of models that got shorter must not take the search away.
    search: models > WITHOUT_SEARCH || query !== '',
    nobody, groups, setup: { kind: 'setup', key: 'setup', disabled: false }, empty: nobody === null && !groups.length,
  };
}
export const NOBODY = 'Никто, только расшифровка';

/** The rows the arrows go through, from top to bottom. */
export function reachable(list: ModelList): Row[] {
  return [list.nobody, ...list.groups.flatMap(group => group.rows), list.setup].filter((row): row is Row => row !== null && !row.disabled);
}
export function isSelected(row: Row): boolean { return 'selected' in row && row.selected; }
/** The row that is highlighted until the person moves to another one. A chosen service that lacks something has no marked
 *  row. Its own line goes before «Никто», the first of all: Enter pressed twice must not turn the answers off. */
export function startRow(state: AppState, rows: Row[]): Row {
  const chosen = chosenService(state.settings);
  const [first] = rows;
  // All the models of the chosen service may be behind the search: then the last row, the way to the window.
  return rows.find(isSelected) ?? rows.find(row => 'id' in row && row.id === chosen) ?? (first!.kind === 'nobody' ? rows.at(-1)! : first!);
}
