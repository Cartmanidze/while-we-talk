import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { commandKey } from './command-pending';
import { ErrorBanner } from './error-banner';
import { Icon } from './icons';
import { filterChats, MAX_LINKED_CHATS, programTitles } from './linked-chats';
import type { ChatInfo, LinkedChat } from './types';

type ChatId = Pick<ChatInfo, 'program' | 'id'>;
interface ChatListProps {
  linked: LinkedChat[]; pending: Set<string>;
  listChats: () => Promise<ChatInfo[]>; onLink: (chat: ChatId) => void; onUnlink: (chat: ChatId) => void;
}

function workedAt(value: string) {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return '';
  const year = date.getFullYear() === new Date().getFullYear() ? undefined : 'numeric';
  return date.toLocaleString('ru-RU', { day: 'numeric', month: 'short', year, hour: '2-digit', minute: '2-digit' });
}

/** The chats of Claude Code and Codex on this computer. A mark links a chat to the open room at once, and the window stays for the next one. */
export function LinkChatDialog({ open, service, error, limits, onDismissError, onClose, ...list }: ChatListProps & {
  open: boolean; /** Who answers now. null: nobody. */ service: string | null;
  error: string | null; limits: (() => void) | null; onDismissError: () => void; onClose: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    if (!open) { dialog.current?.close(); return; }
    if (!dialog.current?.open) dialog.current?.showModal();
    dialog.current?.querySelector<HTMLInputElement>('input[type="search"]')?.focus();
  }, [open]);
  return <dialog ref={dialog} className="settings-dialog link-chat-dialog" aria-labelledby="link-chat-title" onCancel={onClose} onClose={() => { if (!dialog.current?.open) onClose(); }}>
    <div className="dialog-heading"><h2 id="link-chat-title">Привязать чат</h2><button className="icon-button" type="button" aria-label="Закрыть список чатов" onClick={onClose}><Icon name="close" /></button></div>
    <p className="link-chat-intro">Переписку отмеченных чатов получит тот, кто отвечает в этой комнате.{service && ` Сейчас это ${service}.`}</p>
    <ErrorBanner error={error} limits={limits} onDismiss={onDismissError} />
    {/* Made anew each time the window opens: the list is read anew, and the search is empty. */}
    {open && <ChatList {...list} />}
  </dialog>;
}

function ChatList({ linked, pending, listChats, onLink, onUnlink }: ChatListProps) {
  const [chats, setChats] = useState<ChatInfo[] | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [query, setQuery] = useState('');
  useEffect(() => {
    let current = true;
    setFailure(null);
    listChats().then(chats => { if (current) setChats(chats); }, error => { if (current) setFailure(String(error)); });
    return () => { current = false; };
  }, [listChats, attempt]);
  const found = useMemo(() => filterChats(chats ?? [], query), [chats, query]);
  const full = linked.length >= MAX_LINKED_CHATS;
  return <>
    <label className="search-field"><Icon name="search" size={16} /><input type="search" maxLength={200} value={query} onChange={event => setQuery(event.target.value)} placeholder="Название, проект или программа" aria-label="Поиск по чатам" /></label>
    <div className="chat-options">
      {failure ? <div className="chat-options-note" role="alert"><p>{failure}</p><button className="text-button" type="button" onClick={() => setAttempt(attempt + 1)}>Прочитать ещё раз</button></div>
        : !chats ? <p className="chat-options-note" role="status">Читаю список чатов…</p>
        : !found.length ? <p className="chat-options-note" role="status">{chats.length ? 'Ничего не нашлось. Попробуй другое слово.' : 'На этом компьютере нет чатов Claude Code и Codex.'}</p>
        : found.map(chat => {
          const id = { program: chat.program, id: chat.id };
          const linking = pending.has(commandKey('link_chat', id)); const unlinking = pending.has(commandKey('unlink_chat', id));
          // The mark shows the choice at once, and goes back if the app refuses.
          const marked = linking || (!unlinking && linked.some(link => link.program === chat.program && link.id === chat.id));
          return <label className="chat-option" key={`${chat.program}:${chat.id}`}>
            <input type="checkbox" checked={marked} disabled={full && !marked} onChange={() => { if (linking || unlinking) return; if (marked) onUnlink(id); else onLink(id); }} />
            <span><strong title={chat.title}>{chat.title}</strong><span>{[programTitles[chat.program], chat.project, workedAt(chat.updatedAt)].filter(Boolean).join(' · ')}</span></span>
          </label>;
        })}
    </div>
    <p className="field-note" role="status">Привязано {linked.length} из {MAX_LINKED_CHATS}{full && '. Чтобы выбрать другой чат, сними отметку с лишнего.'}</p>
  </>;
}
