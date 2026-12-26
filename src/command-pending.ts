import type { ProviderId } from './types';

const scoped = new Set(['refresh_models', 'select_model', 'select_translation_model', 'connect_provider', 'cancel_provider_login', 'disconnect_api']);
const ofChat = new Set(['link_chat', 'unlink_chat']);
export function commandKey(command: string, args?: Record<string, unknown>): string {
  if (ofChat.has(command)) return `${command}:${args?.program}:${args?.id}`;
  return scoped.has(command) && typeof args?.provider === 'string' ? `${command}:${args.provider}` : command;
}
export function commandPending(pending: Set<string>, command: string, provider?: ProviderId): boolean {
  if (pending.has(command)) return true;
  return provider ? pending.has(`${command}:${provider}`) : [...pending].some(key => key.startsWith(`${command}:`));
}
