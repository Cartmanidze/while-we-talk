import type { Phase, ProviderId, ProviderState } from './types';

/** The one order of the services, in the list and in the window: a choice does not move them. */
export const providerIds: ProviderId[] = ['claude', 'chatgpt', 'antigravity'];
export const providerNames: Record<ProviderId, string> = { chatgpt: 'ChatGPT', antigravity: 'Antigravity', claude: 'Claude Code' };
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
  return id === 'claude' && provider.phase === 'limits' ? { ...phase, label: 'Осталось проверить доплату' } : phase;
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
