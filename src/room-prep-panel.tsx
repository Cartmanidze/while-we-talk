import type { ReactNode } from 'react';
import { cleanPrep, fieldsOverLimit, letterCount, prepIsEmpty, prepLimits, type PrepField } from './room-prep';
import { useRoomPrepDraft } from './use-room-prep-draft';
import type { RoomPrep } from './types';

const numbers = new Intl.NumberFormat('ru-RU');
const prepFields: { field: PrepField; id: string; label: string; rows: number; placeholder?: string; note?: string }[] = [
  { field: 'goal', id: 'prep-goal', label: 'Цель', rows: 2, placeholder: 'Например: тренирую собеседование на Rust-разработчика' },
  { field: 'context', id: 'prep-context', label: 'Контекст', rows: 10, note: 'Резюме, задача, участники — всё, что модели нужно знать.' },
  { field: 'answerStyle', id: 'prep-style', label: 'Как отвечать', rows: 3, placeholder: 'Например: от первого лица, коротко, чтобы сразу сказать вслух' },
  { field: 'terms', id: 'prep-terms', label: 'Имена и термины', rows: 3, placeholder: 'Например: Kubernetes, Kafka, Иванов', note: 'Слова для распознавания речи, через запятую или с новой строки. Чем короче список, тем лучше.' },
];

/**
 * What the model reads before every answer in the room, and the terms speech recognition expects in it.
 * Unsaved edits wait in their room like the draft of a note.
 */
export function RoomPrepPanel({ roomId, saved, chats, hasChats, locked, saving, creating, createLocked, createBlockedReason, onSave, onCreateLike }: {
  /** The section of the linked chats, above the fields. */ chats: ReactNode; hasChats: boolean;
  roomId: string; saved: RoomPrep; locked: boolean; saving: boolean; creating: boolean; createLocked: boolean; createBlockedReason: string;
  onSave: (prep: RoomPrep) => Promise<boolean>; onCreateLike: () => Promise<boolean>;
}) {
  const draft = useRoomPrepDraft(roomId, saved);
  const { prep, dirty } = draft;
  const tooLong = fieldsOverLimit(prep).length > 0;
  const canSave = dirty && !tooLong && !locked && !saving;
  async function save() {
    if (!canSave) return;
    const sent = prep;
    if (await onSave(cleanPrep(sent))) draft.clearIfUnchanged(sent);
  }
  const copyable = !prepIsEmpty(saved) || hasChats;
  const copyNote = dirty ? 'Сначала сохрани подготовку' : createLocked ? createBlockedReason : '';
  return <section className="conversation-panel prep-panel" aria-labelledby="prep-title">
    <div className="panel-heading"><h2 id="prep-title">Подготовка комнаты</h2></div>
    <div className="prep-scroll">
      {chats}
      <p className="field-note">Модель читает цель, контекст и «Как отвечать» перед каждым ответом в этой комнате. Итог учитывает цель и контекст. Имена и термины нужны распознаванию речи.</p>
      {prepFields.map(({ field, id, label, rows, placeholder, note }) => {
        const count = letterCount(prep[field]);
        return <div className="prep-field" key={field}>
          <label className="input-label" htmlFor={id}>{label}</label>
          {/* No maxLength: it counts halves of an emoji, not letters. */}
          <textarea id={id} className="path-input hint-input prep-input" rows={rows} value={prep[field]} placeholder={placeholder}
            aria-describedby={note ? `${id}-note ${id}-count` : `${id}-count`} onChange={event => draft.setPrep({ ...prep, [field]: event.target.value })} />
          <div className="prep-field-footer">
            {note && <span id={`${id}-note`} className="field-note">{note}</span>}
            <span id={`${id}-count`} className={`prep-count${count > prepLimits[field] ? ' error-text' : ''}`}>{numbers.format(count)} из {numbers.format(prepLimits[field])}</span>
          </div>
        </div>;
      })}
    </div>
    <div className="prep-bottom">
      {dirty && <div className="draft-state"><span role="status">{draft.persisted ? 'Есть несохранённые изменения' : 'Есть несохранённые изменения. Они могут потеряться при закрытии окна'}</span><button className="text-button" type="button" disabled={saving} onClick={draft.discard}>Отменить изменения</button></div>}
      {tooLong && <p id="prep-too-long" className="field-note error-text">Сократи текст, чтобы сохранить</p>}
      <div className="prep-actions">
        <button className="button button-primary" type="button" disabled={!canSave} aria-describedby={tooLong ? 'prep-too-long' : undefined} onClick={() => void save()}>{saving ? 'Сохраняю…' : 'Сохранить'}</button>
        {copyable && <button className="button button-secondary" type="button" disabled={dirty || createLocked || creating || locked} aria-describedby={copyNote ? 'prep-copy-note' : undefined} onClick={() => void onCreateLike()}>{creating ? 'Создаю комнату…' : 'Новая комната с такой же подготовкой'}</button>}
      </div>
      {copyable && copyNote && <p id="prep-copy-note" className="field-note" role="status">{copyNote}</p>}
    </div>
  </section>;
}
