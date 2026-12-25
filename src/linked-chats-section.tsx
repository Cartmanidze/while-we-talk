import { useRef } from 'react';
import { commandPending } from './command-pending';
import { Icon } from './icons';
import { chatStatus, leftOutNote, programTitles } from './linked-chats';
import type { LinkedChat } from './types';

/** The chats of Claude Code and Codex that the model reads before every answer in the room. */
export function LinkedChatsSection({ chats, locked, pending, onAdd, onUnlink }: {
  chats: LinkedChat[]; locked: boolean; pending: Set<string>; onAdd: () => void; onUnlink: (chat: LinkedChat) => Promise<boolean>;
}) {
  const add = useRef<HTMLButtonElement>(null);
  // The pressed button leaves with its line: without this the keyboard would start from the top of the window.
  async function unlink(chat: LinkedChat) { if (await onUnlink(chat)) add.current?.focus(); }
  return <section className="linked-chats" aria-labelledby="linked-chats-title">
    <div className="linked-chats-heading">
      <h3 id="linked-chats-title">Чаты Claude Code и Codex</h3>
      <button ref={add} className="button button-secondary" type="button" disabled={locked} onClick={onAdd}><Icon name="plus" size={16} />Привязать чат</button>
    </div>
    <p className="field-note">{chats.length
      ? 'Перед каждым ответом модель читает свежую переписку этих чатов. Вывод команд и содержимое файлов к ней не попадают.'
      : 'Привяжи чат, и ответы в этой комнате будут учитывать его переписку.'}</p>
    {chats.length > 0 && <ul>{chats.map(chat => <li key={`${chat.program}:${chat.id}`} className={leftOutNote([chat]) ? 'left-out' : undefined}>
      <div><strong title={chat.title}>{chat.title}</strong><span>{[programTitles[chat.program], chat.project, chatStatus(chat)].filter(Boolean).join(' · ')}</span></div>
      <button className="text-button" type="button" disabled={locked || commandPending(pending, 'unlink_chat')} aria-label={`Отвязать чат "${chat.title}"`} onClick={() => void unlink(chat)}>Отвязать</button>
    </li>)}</ul>}
  </section>;
}
