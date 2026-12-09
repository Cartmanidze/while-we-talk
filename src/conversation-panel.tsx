import { Fragment, useEffect, useMemo, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Icon, type IconName } from './icons';
import { entryIntro, footerLines, historyWindow, MAX_MESSAGE_BYTES, messageBytes, sourceLabel } from './room-helpers';
import type { HistorySource, TranscriptEntry } from './types';
import { MarkdownContent } from './markdown-content';
import { useRoomDraft } from './use-room-draft';
import { useHistoryScroll } from './use-history-scroll';

const sourceIcons: Record<HistorySource, IconName> = { microphone: 'mic', system: 'speaker', user: 'edit', assistant: 'spark', screenshot: 'image' };
const fullTime = new Intl.DateTimeFormat('ru-RU', { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
const shortTime = new Intl.DateTimeFormat('ru-RU', { hour: '2-digit', minute: '2-digit' });
const dayOnly = new Intl.DateTimeFormat('ru-RU', { day: 'numeric', month: 'long' });
const dayWithYear = new Intl.DateTimeFormat('ru-RU', { day: 'numeric', month: 'long', year: 'numeric' });
function timeLabel(value: string) {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? '' : fullTime.format(date);
}
function clockLabel(value: string) {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? '' : shortTime.format(date);
}
function dayLabel(value: string) {
  const date = new Date(value);
  return (date.getFullYear() === new Date().getFullYear() ? dayOnly : dayWithYear).format(date);
}

function AssistantReply({ entry }: { entry: TranscriptEntry }) {
  const [open, setOpen] = useState(false);
  const date = new Date(entry.at);
  const time = Number.isNaN(date.getTime()) ? '' : shortTime.format(date);
  return <details className="history-reply" onToggle={event => setOpen(event.currentTarget.open)}>
    <summary><Icon name="chevron" size={15} />Ответ модели{time && <time dateTime={entry.at} title={timeLabel(entry.at)}> · {time}</time>}</summary>
    {open && <MarkdownContent text={entry.text} />}
  </details>;
}

/** A screenshot from Ctrl+Alt+S. The app reads its picture only when the row appears. */
function ScreenshotPicture({ roomId, image }: { roomId: string; image: string }) {
  const [picture, setPicture] = useState<{ source: string } | { error: string } | null>(null);
  useEffect(() => {
    let current = true;
    invoke<string>('read_screenshot', { roomId, image }).then(
      source => { if (current) setPicture({ source }); },
      error => { if (current) setPicture({ error: String(error) }); });
    return () => { current = false; };
  }, [roomId, image]);
  if (!picture) return <div className="screenshot-loading" role="status">Загружаю снимок…</div>;
  if ('error' in picture) return <p className="screenshot-missing">Не удалось показать снимок. {picture.error}</p>;
  return <img className="screenshot-picture" src={picture.source} alt="Снимок экрана" />;
}

/** A translation is in the other language of the pair. */
function otherLanguage(language: TranscriptEntry['language']) {
  return language === 'ru' ? 'en' : language === 'en' ? 'ru' : undefined;
}

const plural = new Intl.PluralRules('ru');
function newReplies(count: number) {
  const form = plural.select(count);
  return `${count} ${form === 'one' ? 'новая реплика' : form === 'few' ? 'новые реплики' : 'новых реплик'}`;
}

export function ConversationPanel({ roomId, visible = true, focusEntryId = null, focusRequestId = 0, focusPending = false, entries, listening, total, loadingEarlier, adding, addEnabled, blockedReason, contextStatus, compaction, onLoadMore, onAddMessage }: {
  roomId: string; visible?: boolean; focusEntryId?: string | null; focusRequestId?: number; focusPending?: boolean;
  entries: TranscriptEntry[]; listening: boolean; total: number;
  loadingEarlier: boolean; adding: boolean; addEnabled: boolean; blockedReason: string; contextStatus: string; compaction: string | null;
  onLoadMore: (before: number) => Promise<boolean>; onAddMessage: (text: string) => Promise<boolean>;
}) {
  const history = useHistoryScroll({ roomId, entries, total, visible, focusEntryId, focusRequestId, focusPending });
  const { text: draft, persisted, setText: setDraft, clear: clearDraft, clearIfUnchanged } = useRoomDraft(roomId);
  const bytes = useMemo(() => messageBytes(draft), [draft]);
  const oversized = bytes > MAX_MESSAGE_BYTES;
  const page = historyWindow(history.shownTotal, history.shown.length);
  // While listening the conversation needs the height, so an empty note is one line.
  // The first typed character brings back the full field and the reminder about saving.
  const compact = listening && !draft;
  const footer = footerLines(contextStatus, compaction, listening);

  async function addMessage() {
    if (!addEnabled || adding || oversized || !draft.trim()) return;
    const sentText = draft;
    if (await onAddMessage(sentText)) { clearIfUnchanged(sentText); history.followLatest(); }
  }

  return <section className="conversation-panel history-panel" aria-labelledby="conversation-title">
    <div className="panel-heading history-toolbar"><h2 id="conversation-title">История разговора</h2>
      {total > 0 && <span>{page.remaining > 0 ? `Показано ${history.shown.length} из ${total}` : `Записей: ${total}`}</span>}
    </div>
    <div className="history-viewport">
      <div className="transcript-scroll" ref={history.scroll} onScroll={history.trackScroll} role="log" aria-label="История комнаты" aria-live={loadingEarlier ? 'off' : 'polite'} aria-relevant="additions text" tabIndex={0}>
        {page.remaining > 0 && <div className="load-history"><button className="text-button" type="button" disabled={loadingEarlier || !addEnabled} onClick={() => void history.loadEarlier(onLoadMore)}>{loadingEarlier ? 'Загружаю историю…' : `Ещё записи · ${page.nextPage}`}</button></div>}
        {history.shown.length === 0 ? <div className="empty-conversation"><h3>{listening ? 'Слушаю…' : 'Пока нет реплик'}</h3><p>{listening ? 'После паузы здесь появится текст фразы.' : 'Включи расшифровку или напиши первую реплику ниже.'}</p></div>
          : <div className="transcript-list">{history.shown.map((entry, index) => {
            const matched = entry.id === focusEntryId && !focusPending;
            const intro = entryIntro(history.shown[index - 1], entry);
            // A phrase found by search always says who spoke and when.
            const heading = intro.heading || matched;
            return <Fragment key={entry.id}>
              {intro.newDay && <div className="transcript-day"><span>{dayLabel(entry.at)}</span></div>}
              <article className={`transcript-entry source-${entry.source}${heading ? '' : ' continues'}${matched ? ' search-match' : ''}`} data-entry-id={entry.id} tabIndex={matched ? -1 : undefined}>
                {matched && <span className="search-match-badge">Найденная запись</span>}
                {entry.source === 'assistant' ? <AssistantReply entry={entry} /> : <>
                  {heading && <div className="entry-meta"><span className="entry-source"><Icon name={sourceIcons[entry.source]} size={13} />{sourceLabel(entry.source)}</span><time dateTime={entry.at} title={timeLabel(entry.at)}>{clockLabel(entry.at)}</time></div>}
                  {entry.source === 'screenshot' && entry.image
                    ? <ScreenshotPicture roomId={roomId} image={entry.image} />
                    : <p title={heading ? undefined : timeLabel(entry.at)} lang={entry.language}>{entry.text}</p>}
                  {entry.translation && <p className="entry-translation" lang={otherLanguage(entry.language)}>{entry.translation}</p>}
                </>}
              </article>
            </Fragment>;
          })}</div>}
        {listening && history.shown.length > 0 && history.unread === 0 && <div className="listening-tail"><span className="status-dot online" />Слушаю дальше…</div>}
      </div>
      {history.unread > 0 && <button type="button" className="jump-latest button button-primary" onClick={() => { history.followLatest(); history.scroll.current?.focus({ preventScroll: true }); }}><Icon name="arrow" size={16} />{newReplies(history.unread)}</button>}
    </div>
    <form className={`message-composer${compact ? ' is-compact' : ''}`} onSubmit={event => { event.preventDefault(); void addMessage(); }}>
      <textarea id="message-draft" value={draft} rows={compact ? 1 : 2} disabled={adding || (!listening && !addEnabled)} onChange={event => setDraft(event.target.value)} placeholder={listening ? 'Заметка. Сохранить можно после остановки' : 'Напиши вопрос или заметку…'} aria-label="Вопрос или заметка" aria-describedby="message-note" onKeyDown={event => { if (event.ctrlKey && event.key === 'Enter') { event.preventDefault(); event.stopPropagation(); void addMessage(); } }} />
      {(draft || !persisted) && <div className="draft-state"><span role="status">{persisted ? 'Черновик останется здесь, пока открыто окно' : 'Черновик может потеряться при закрытии окна'}</span><button className="text-button" type="button" disabled={adding || !draft} onClick={clearDraft}>Очистить черновик</button></div>}
      <div className={`composer-footer${compact ? ' sr-only' : ''}`}><span id="message-note" className={oversized ? 'error-text' : ''}>{oversized ? 'Текст больше 1 МБ. Раздели его на несколько реплик.' : listening ? 'Останови расшифровку, чтобы сохранить реплику.' : !addEnabled && blockedReason ? blockedReason : 'Ctrl+Enter сохраняет текст в комнате'}</span><button className="button button-secondary" type="submit" disabled={!addEnabled || adding || oversized || !draft.trim()}>{adding ? 'Сохраняю реплику…' : 'Сохранить реплику'}</button></div>
    </form>
    {footer.length > 0 && <div className="context-footer">{footer.map(line => <span key={line}>{line}</span>)}</div>}
  </section>;
}
