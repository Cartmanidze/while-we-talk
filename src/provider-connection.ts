import type { ApiCode, ApiConnection, Phase, ProviderId, ProviderState, Settings, Subscription } from './types';

const subscriptions: Record<Subscription, string> = { claude: 'Claude Code', chatgpt: 'ChatGPT', antigravity: 'Antigravity' };
/** The one order of the services, in the list and in the window: a choice does not move them. */
export function serviceIds(settings: Settings): ProviderId[] {
  return [...Object.keys(subscriptions) as Subscription[], ...settings.connections.map(connection => connection.code)];
}
/** A service by a key and not by a subscription. */
export function isApi(id: ProviderId): id is ApiCode { return id.startsWith('api-'); }
export function connectionOf(settings: Settings, id: ProviderId): ApiConnection | null {
  return settings.connections.find(connection => connection.code === id) ?? null;
}
export function serviceName(settings: Settings, id: ProviderId): string {
  return isApi(id) ? connectionOf(settings, id)?.name ?? '' : subscriptions[id];
}
export interface ConnectionPhase {
  label: string;
  /** The service may be chosen for answers. */
  canChoose: boolean;
  /** An answer may be asked: the service works, or a try will show whether it does. */
  canAnswer: boolean;
}
const phases: Record<Phase, ConnectionPhase> = {
  working: { label: 'Работает', canChoose: true, canAnswer: true },
  checking: { label: 'Проверяю…', canChoose: true, canAnswer: true },
  unavailable: { label: 'Не отвечает, пробую снова', canChoose: true, canAnswer: true },
  limits: { label: 'Осталось проверить лимит', canChoose: true, canAnswer: false },
  extraUsage: { label: 'Включена доплата сверх подписки', canChoose: true, canAnswer: false },
  model: { label: 'Выбери модель', canChoose: true, canAnswer: false },
  auth: { label: 'Жду входа в браузере…', canChoose: false, canAnswer: false },
  signedOut: { label: 'Нужен вход', canChoose: false, canAnswer: false },
  missing: { label: 'Не найден', canChoose: false, canAnswer: false },
  unsuitable: { label: 'Не подходит', canChoose: false, canAnswer: false },
};
/** The only place with the names of the states. */
export function connectionPhase(id: ProviderId, provider: ProviderState): ConnectionPhase {
  const phase = phases[provider.phase];
  if (id === 'claude' && provider.phase === 'limits') return { ...phase, label: 'Осталось проверить доплату' };
  return isApi(id) && provider.phase === 'signedOut' ? { ...phase, label: 'Ключ не принят' } : phase;
}
/** The text is about the limit of ChatGPT: the link to its limits belongs next to it. */
export function chatgptLimit(text: string | null | undefined, limitText: string): boolean {
  return Boolean(text && limitText) && text!.includes(limitText);
}
/** «Проверить сейчас» may go: no other change of the connection is under way, and there is something to check.
 * The login of ChatGPT lives in the app; the others may be signed in elsewhere. */
export function canCheckNow(id: ProviderId, provider: ProviderState): boolean {
  return !provider.loading && !provider.authPending && (id !== 'chatgpt' || provider.connected);
}
