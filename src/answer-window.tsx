import { useCallback, useEffect } from 'react';
import { answerControls } from './answer-state';
import { ErrorBanner } from './error-banner';
import { windowShortcut } from './hotkeys';
import { Icon } from './icons';
import { leftOutNote } from './linked-chats';
import { MarkdownContent } from './markdown-content';
import { answerSetup, asSentence } from './model-choice';
import { chatgptLimit } from './provider-connection';
import { useAnswerText } from './use-answer-text';
import { useAppState } from './use-app-state';
import { useLoneKeys } from './use-lone-keys';

/** By these keys the browser inside the app opens its search, its printing and its questions. */
const ofBrowser = (event: KeyboardEvent) => !event.altKey && (/^F\d+$/.test(event.code) || (event.ctrlKey && /^Key[^AC]$/.test(event.code)));

/** The answer in a window of its own, above all programs. Windows hides this very window from capture. What is drawn beside it in
    windows of their own, as a tooltip, a list or the menu of the right button, WebView2 159 hides too, but nobody promises that.
    So there are none of them here. */
export function AnswerWindow() {
  const { state, run, pending, connected, error, dismissError } = useAppState();
  const { answer } = state;
  const { answerBusy, summaryBusy, canAnswer, blockedReason } = answerControls(state, connected, pending);
  const busy = answerBusy && !summaryBusy;
  const setup = answerSetup(state);
  const keys = state.settings.loneKeys;
  const { body, onScroll, copied, copyError, copy } = useAnswerText(answer);
  const ask = useCallback((detailed: boolean) => { if (canAnswer) void run('request_answer', { detailed }); }, [canAnswer, run]);
  useLoneKeys(keys, key => ask(key === 'alt'));
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const shortcut = windowShortcut(event);
      if (shortcut === 'answer' || shortcut === 'detailedAnswer') { event.preventDefault(); ask(shortcut === 'detailedAnswer'); }
      else if (ofBrowser(event)) event.preventDefault();
    };
    const refuse = (event: Event) => event.preventDefault();
    window.addEventListener('keydown', onKey);
    window.addEventListener('contextmenu', refuse);
    window.addEventListener('dragstart', refuse);
    return () => { window.removeEventListener('keydown', onKey); window.removeEventListener('contextmenu', refuse); window.removeEventListener('dragstart', refuse); };
  }, [ask]);

  const limits = chatgptLimit(error, state.limitText) ? () => void run('open_provider_usage', { provider: 'chatgpt' }) : null;
  const leftOut = leftOutNote(state.linkedChats);
  const reason = setup ? `${asSentence(setup.title)} ${asSentence(setup.text)}` : blockedReason;
  const hint = keys ? 'Ctrl - быстрый ответ, Alt - подробный.' : 'Нажми "Ответ" или "Подробно".';
  return <main className="answer-window" aria-labelledby="answer-title">
    <header className="answer-window-bar answer-heading" data-tauri-drag-region="deep">
      <h1 id="answer-title">Ответ</h1>
      <span className="answer-tools">
        {answer.text && <button className="icon-button" type="button" aria-label={copied ? 'Ответ скопирован' : 'Скопировать ответ'} onClick={() => void copy()}><Icon name={copied ? 'check' : 'copy'} size={15} /></button>}
        <button className="icon-button" type="button" aria-label="Вернуть ответ в главное окно" onClick={() => void run('set_answer_out', { out: false })}><Icon name="close" size={16} /></button>
      </span>
    </header>
    <ErrorBanner error={error} limits={limits} onDismiss={dismissError} />
    {connected && <>
      <div className="answer-scroll" ref={body} onScroll={onScroll} aria-busy={busy}>
        {answer.text ? <div className="answer-text"><MarkdownContent text={answer.text} tooltips={false} />{answer.streaming && <span className="stream-cursor" aria-label="Модель отвечает…" />}</div> : <div className="empty-answer">
          <h2>{busy ? 'Готовлю ответ…' : setup?.title ?? 'Ответ по разговору'}</h2>
          {busy ? <p>{state.contextStatus || 'Можно остановить ответ в любой момент.'}</p> : setup ? <p>{asSentence(setup.text)}</p> : blockedReason ? <p role="status">{blockedReason}</p> : <p>{hint}</p>}
        </div>}
      </div>
      <div className="answer-window-actions">
        {busy ? <button className="button cancel-answer" type="button" onClick={() => void run('cancel_answer')}><Icon name="stop" size={16} />Остановить</button>
          : setup ? <button className="button button-primary" type="button" onClick={() => void run('show_models')}>{setup.action}</button>
          : <>
            <button className="button button-primary" type="button" disabled={!canAnswer} aria-keyshortcuts="Control+Enter" onClick={() => ask(false)}>Ответ{keys && <kbd>Ctrl</kbd>}</button>
            <button className="button button-secondary" type="button" disabled={!canAnswer} aria-keyshortcuts="Control+Shift+Enter" onClick={() => ask(true)}>Подробно{keys && <kbd>Alt</kbd>}</button>
          </>}
        {copyError && <p className="error-text" role="status">Выдели ответ и скопируй его вручную.</p>}
        {!busy && answer.text && reason && <p role="status">{reason}</p>}
        {leftOut && !setup && <p className="answer-left-out" role="status">{leftOut}</p>}
      </div>
    </>}
  </main>;
}
