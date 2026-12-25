import type { ChatInfo, ChatProgram, LinkedChat } from './types';

/** The same limit as `MAX_LINKED_CHATS` in Rust. */
export const MAX_LINKED_CHATS = 5;
export const programTitles: Record<ChatProgram, string> = { claudeCode: 'Claude Code', codex: 'Codex' };

export function sizeLabel(bytes: number): string { return `${Math.max(1, Math.round(bytes / 1024))} КБ`; }

/** The answers go without this chat, and the person may not expect it. */
function leftOut(chat: LinkedChat): boolean { return chat.state === 'missing' || (chat.state === 'ready' && chat.room === 0); }

/** How long the conversation of a chat is and how much of it goes to the model. */
export function chatStatus(chat: LinkedChat): string {
  if (chat.state === 'reading') return 'читаю…';
  if (chat.state === 'missing') return 'не найден или не читается';
  const size = sizeLabel(chat.bytes) + (chat.beginningLost ? ', начало чата не найдено' : '');
  if (chat.room === null) return size;
  if (chat.room === 0) return `${size}, не помещается в модель`;
  if (chat.room < chat.bytes) return `${size}, уходит новая часть, до ${sizeLabel(chat.room)}`;
  return `${size}, ${chat.beginningLost ? 'остальное ' : ''}уходит целиком`;
}

/** Chats with every word of the query in the title, the project or the name of the program. */
export function filterChats(chats: ChatInfo[], query: string): ChatInfo[] {
  const words = query.toLocaleLowerCase('ru').split(/\s+/).filter(Boolean);
  return chats.filter(chat => {
    const text = `${chat.title} ${chat.project} ${programTitles[chat.program]}`.toLocaleLowerCase('ru');
    return words.every(word => text.includes(word));
  });
}

/** What the answer panel says about the chats the model does not get. Empty: it gets something of each. */
export function leftOutNote(chats: LinkedChat[]): string {
  const out = chats.filter(leftOut);
  const sentence = (chats: LinkedChat[], one: string, many: string) => {
    const titles = chats.map(chat => `"${chat.title}"`).join(', ');
    return chats.length === 0 ? '' : chats.length === 1 ? `Ответы идут без чата ${titles}: он ${one}.` : `Ответы идут без чатов ${titles}: они ${many}.`;
  };
  return [
    sentence(out.filter(chat => chat.state === 'missing'), 'не найден или не читается', 'не найдены или не читаются'),
    sentence(out.filter(chat => chat.state !== 'missing'), 'не помещается в модель', 'не помещаются в модель'),
  ].filter(Boolean).join(' ');
}
