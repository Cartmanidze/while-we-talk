import { useEffect, useRef } from 'react';
import { Icon } from './icons';
import type { AppState } from './types';
import { asSentence, type AnswerSetup } from './model-choice';
import { MarkdownContent } from './markdown-content';
import { useAnswerText } from './use-answer-text';

function duration(value: number | null) {
  return value === null ? '—' : `${new Intl.NumberFormat('ru-RU', { maximumFractionDigits: 2 }).format(value / 1000)} с`;
}

export function AnswerPanel({ answer, busy, enabled, setup, setupBusy, blockedReason, note, contextStatus, folded, onFold, out, onOut, keys, onSetup, onAnswer, onDetailed, onCancel }: {
  answer: AppState['answer']; busy: boolean; enabled: boolean;
  /** What is missing for an answer: it stands in place of the buttons that ask for one. */
  setup: AnswerSetup | null; setupBusy: boolean;
  blockedReason: string; /** What the answers go without; empty when there is nothing to say. */ note: string; contextStatus: string; folded: boolean; onFold: (folded: boolean) => void;
  /** The answer is in a window of its own, and only a strip is left here. */
  out: boolean; onOut: (out: boolean) => void;
  /** Ctrl and Alt on their own ask for an answer. */
  keys: boolean;
  onSetup: () => void; onAnswer: () => void; onDetailed: () => void; onCancel: () => void;
}) {
  const { body, onScroll, copied, copyError, copy } = useAnswerText(answer);
  const toggle = useRef<HTMLButtonElement>(null);
  const outToggle = useRef<HTMLButtonElement>(null);
  const refocus = useRef<'fold' | 'out' | null>(null);
  // Folding draws the panel anew, with another button in place of the pressed one.
  // The focus moves to that button, so the keyboard can fold and unfold without searching for it.
  useEffect(() => {
    if (!refocus.current) return;
    ((refocus.current === 'out' && outToggle.current) || toggle.current)?.focus();
    refocus.current = null;
  }, [folded, out]);
  function fold(next: boolean) { refocus.current = 'fold'; onFold(next); }
  function moveOut(next: boolean) { refocus.current = 'out'; onOut(next); }

  // Folded, the panel leaves its width to the conversation and keeps the two actions at hand.
  // With nothing to ask, only one of them is left: the other would never work.
  if (folded || out) return <section className="answer-panel is-folded" aria-labelledby="answer-title">
    <button ref={toggle} className="icon-button" type="button" aria-expanded={false} aria-label={out ? 'Вернуть ответ' : 'Показать ответ'} title={out ? 'Вернуть ответ в это окно' : 'Показать ответ'} onClick={() => (out ? moveOut(false) : fold(false))}>{out ? <Icon name="popout" size={18} /> : <Icon name="chevron" size={18} style={{ transform: 'rotate(90deg)' }} />}</button>
    {!setup && <button className="icon-button" type="button" aria-label="Получить ответ" title={`Получить ответ · ${keys ? 'Ctrl' : 'Ctrl+Enter'}`} disabled={busy || !enabled} onClick={onAnswer}><Icon name="spark" size={18} /></button>}
    <h2 id="answer-title" className="answer-rail-title">Ответ</h2>
  </section>;

  return <section className="answer-panel" aria-labelledby="answer-title">
    <div className="panel-heading answer-heading">
      <h2 id="answer-title">Ответ</h2>
      <span className="answer-tools">
        {answer.text && <button className="icon-button" type="button" onClick={() => void copy()} title={copied ? 'Скопировано' : 'Скопировать ответ'} aria-label={copied ? 'Ответ скопирован' : 'Скопировать ответ'}><Icon name={copied ? 'check' : 'copy'} size={16} /></button>}
        <button ref={outToggle} className="icon-button" type="button" aria-label="Вынести на экран" title="Вынести на экран: ответ будет в своём окне поверх всех программ" onClick={() => moveOut(true)}><Icon name="popout" size={17} /></button>
        <button ref={toggle} className="icon-button" type="button" aria-expanded aria-label="Свернуть ответ" title="Свернуть ответ: разговору станет шире" onClick={() => fold(true)}><Icon name="chevron" size={17} style={{ transform: 'rotate(-90deg)' }} /></button>
      </span>
    </div>
    <div className="answer-scroll" ref={body} onScroll={onScroll} aria-busy={busy}>
      {answer.text ? <div className="answer-text"><MarkdownContent text={answer.text} />{answer.streaming && <span className="stream-cursor" aria-label="Модель отвечает…" />}</div> : <div className="empty-answer">
        <h3>{busy ? 'Готовлю ответ…' : setup?.title ?? 'Ответ по разговору'}</h3>
        <p>{busy ? contextStatus || 'Можно остановить ответ в любой момент.' : setup ? asSentence(setup.text) : 'Добавь вопрос в разговор, затем нажми «Получить ответ».'}</p>
      </div>}
    </div>
    <div className="answer-bottom">
      {(answer.firstTokenMs !== null || answer.totalMs !== null) && <details className="answer-timing"><summary>Время ответа</summary><div className="answer-metrics"><div><span>До первых слов</span><strong>{duration(answer.firstTokenMs)}</strong></div><div><span>До конца ответа</span><strong>{duration(answer.totalMs)}</strong></div></div></details>}
      {copyError && <p className="field-note error-text" role="status">Выдели ответ и скопируй его вручную.</p>}
      {note && !setup && <p className="answer-left-out" role="status">{note}</p>}
      {busy ? <button className="button answer-action cancel-answer" type="button" onClick={onCancel}><Icon name="stop" size={17} /><span>Остановить ответ</span></button>
        : setup ? <>{answer.text && <p className="answer-setup-reason">{asSentence(setup.title)} {asSentence(setup.text)}</p>}
          <button className="button button-primary answer-action" type="button" disabled={setupBusy} onClick={onSetup}>{setup.action}<Icon name="arrow" size={17} /></button></>
        : <div className="answer-actions">
          <button className="button button-primary answer-action" type="button" onClick={onAnswer} disabled={!enabled} aria-keyshortcuts="Control+Enter"><Icon name="spark" size={18} /><span>Получить ответ</span><kbd>{keys ? 'Ctrl' : 'Ctrl ↵'}</kbd></button>
          <button className="button button-secondary answer-detailed" type="button" onClick={onDetailed} disabled={!enabled} title={`Подробный ответ с размышлением · ${keys ? 'Alt' : 'Ctrl+Shift+Enter'}`} aria-keyshortcuts="Control+Shift+Enter">Подробно{keys && <kbd>Alt</kbd>}</button>
        </div>}
      {!busy && !enabled && !setup && <p className="answer-footnote" role="status">{blockedReason}</p>}
    </div>
  </section>;
}
