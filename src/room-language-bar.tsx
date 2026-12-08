import { Icon } from './icons';
import { speechLanguages, translationLabel } from './room-helpers';
import type { RunCommand, SpeechLanguage, TranslationState } from './types';

/**
 * The line under the room title: the language the room is spoken in, whether its speech is
 * translated, and how translation goes. Listening, an answer and a summary leave it open.
 */
export function RoomLanguageBar({ roomId, language, translate, translation, locked, pending, run }: {
  roomId: string; language: SpeechLanguage; translate: boolean; translation: TranslationState;
  locked: boolean; pending: Set<string>; run: RunCommand;
}) {
  return <div className="room-language-bar" role="group" aria-label="Язык и перевод комнаты">
    <div className="language-choice">
      <label htmlFor="room-language">Язык речи</label>
      <div className="select-wrap"><select id="room-language" value={language} disabled={locked || pending.has('set_room_language')}
        onChange={event => void run('set_room_language', { roomId, language: event.target.value })}>
        {speechLanguages.map(item => <option key={item.value} value={item.value}>{item.label}</option>)}
      </select><Icon name="chevron" size={13} /></div>
    </div>
    <label className="translate-choice"><input type="checkbox" checked={translate} disabled={locked || pending.has('set_room_translation')}
      onChange={event => void run('set_room_translation', { roomId, translate: event.target.checked })} /><span>{translationLabel(language)}</span></label>
    {translate && <TranslationStatus roomId={roomId} translation={translation} locked={locked} pending={pending} run={run} />}
  </div>;
}

function TranslationStatus({ roomId, translation, locked, pending, run }: {
  roomId: string; translation: TranslationState; locked: boolean; pending: Set<string>; run: RunCommand;
}) {
  const { working, stopped, missed, missedRunning } = translation;
  if (!working && !stopped && !missed) return null;
  return <div className="translation-status">
    {working && <span className="translation-working"><span className="status-dot online" />Перевожу…</span>}
    {stopped && <span className="translation-stopped"><span role="status">{stopped}</span>
      <button className="text-button" type="button" disabled={locked || pending.has('continue_translation')} onClick={() => void run('continue_translation', { roomId })}>Продолжить</button></span>}
    {missed > 0 && <span className="translation-missed"><span>Без перевода: {missed}</span>
      <button className="text-button" type="button" disabled={locked || missedRunning || pending.has('translate_missed')} onClick={() => void run('translate_missed', { roomId })}>Перевести</button></span>}
  </div>;
}
