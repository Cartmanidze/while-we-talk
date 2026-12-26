import { Icon } from './icons';
import { speechLanguages, translationLabel } from './room-helpers';
import type { Phase, RunCommand, SpeechLanguage, TranslationState } from './types';

/**
 * The line under the room title: the language the room is spoken in, whether its speech is
 * translated and by whom, and how translation goes. Listening, an answer and a summary leave it open.
 */
export function RoomLanguageBar({ roomId, language, translate, translation, servicePhase, translator, translatorGone, onTranslator, limits, locked, pending, run }: {
  roomId: string; language: SpeechLanguage; translate: boolean; translation: TranslationState;
  /** The state of the service that translates. null: nobody does. The room keeps its setting, and translation waits. */
  servicePhase: Phase | null;
  /** The name of the service that translates, when it is not the one that answers. */
  translator: string | null;
  /** The service that translated was removed: the person has to choose another one, and `onTranslator` leads there. */
  translatorGone: boolean; onTranslator: () => void;
  /** The limit of ChatGPT stopped translation: opens its limits. null: something else did, or nothing. */
  limits: (() => void) | null;
  locked: boolean; pending: Set<string>; run: RunCommand;
}) {
  const words = translatorGone ? 'Перевод: выбери, кто переводит' : servicePhase === null ? 'Перевод: нужна модель' : translationLabel(language);
  return <div className="room-language-bar" role="group" aria-label="Язык и перевод комнаты">
    <div className="language-choice">
      <label htmlFor="room-language">Язык речи</label>
      <div className="select-wrap"><select id="room-language" value={language} disabled={locked || pending.has('set_room_language')}
        onChange={event => void run('set_room_language', { roomId, language: event.target.value })}>
        {speechLanguages.map(item => <option key={item.value} value={item.value}>{item.label}</option>)}
      </select><Icon name="chevron" size={13} /></div>
    </div>
    <label className={servicePhase === null ? 'translate-choice waiting' : 'translate-choice'}><input type="checkbox" checked={translate} disabled={servicePhase === null || locked || pending.has('set_room_translation')}
      onChange={event => void run('set_room_translation', { roomId, translate: event.target.checked })} /><span>{words}</span>
      {translator !== null && <span className="translator-name" title={translator}>· {translator}</span>}</label>
    {translatorGone && <button className="text-button" type="button" onClick={onTranslator}>Открыть модели</button>}
    {translate && servicePhase !== null && <TranslationStatus roomId={roomId} translation={translation} servicePhase={servicePhase} limits={limits} locked={locked} pending={pending} run={run} />}
  </div>;
}

function TranslationStatus({ roomId, translation, servicePhase, limits, locked, pending, run }: {
  roomId: string; translation: TranslationState; servicePhase: Phase; limits: (() => void) | null; locked: boolean; pending: Set<string>; run: RunCommand;
}) {
  const { working, stopped, waiting, missed, missedRunning } = translation;
  // A wait for the service is told first: until it ends, «Продолжить» after a refusal would change nothing.
  const reason = waiting ?? stopped;
  // A silent service may be tried at once; where a sign-in or a model is missing, a new try would change nothing.
  const canTry = waiting === null || servicePhase === 'unavailable';
  if (!working && !reason && !missed) return null;
  return <div className="translation-status">
    {working && !waiting && <span className="translation-working"><span className="status-dot online" />Перевожу…</span>}
    {reason && <span className={waiting ? 'translation-stopped waiting' : 'translation-stopped'}><span role="status">{reason}</span>
      {limits && !waiting && <button className="text-button" type="button" onClick={limits}>Лимиты ChatGPT</button>}
      {canTry && <button className="text-button" type="button" disabled={locked || pending.has('continue_translation')} onClick={() => void run('continue_translation', { roomId })}>Продолжить</button>}</span>}
    {missed > 0 && <span className="translation-missed"><span>Без перевода: {missed}</span>
      <button className="text-button" type="button" disabled={locked || missedRunning || !canTry || pending.has('translate_missed')} onClick={() => void run('translate_missed', { roomId })}>Перевести</button></span>}
  </div>;
}
