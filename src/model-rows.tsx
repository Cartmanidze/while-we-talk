import { useEffect, useState } from 'react';
import { RecognitionCard } from './recognition-card';
import type { CardAction } from './card-view';
import { suits, usualFirst, usualRow } from './recognition';
import { removalQuestion, turboRow } from './turbo';
import type { AppState } from './types';

/** The models of recognition with their buttons, on the first card and in the settings. The buttons act at once and do not
    wait for "Сохранить". */
export function ModelRows({ state, onPress, onLicense }: {
  state: Pick<AppState, 'recognition' | 'audioReady' | 'turbo'>; onPress: (action: CardAction) => void; onLicense: () => void;
}) {
  const { recognition, turbo } = state;
  const [asks, setAsks] = useState(false);
  // The question about the removal belongs to the state in which it was asked.
  useEffect(() => setAsks(false), [turbo?.stage]);
  // One for both: a change in one row moves the buttons of the other too.
  const row = { row: true, stage: [recognition?.stage, state.audioReady, turbo?.stage, asks].join(), locked: turbo?.locked };
  function pressTurbo(action: CardAction) {
    const removes = 'turbo' in action && action.turbo === 'remove';
    // The first "Удалить" only asks, and "Отмена" only takes the question away.
    setAsks(removes && !asks);
    if (removes === asks) onPress(action);
  }
  const rows = [
    turbo && <RecognitionCard key="turbo" label="Turbo" {...row} view={asks ? removalQuestion : turboRow(turbo, usualFirst(recognition))} onPress={pressTurbo} onLink={onLicense} />,
    <RecognitionCard key="usual" label="Обычная модель" {...row} view={usualRow(state)} onPress={onPress} />,
  ];
  // Where Turbo cannot work, it has only that to say.
  return <div className="recognition-rows">{suits(turbo) ? rows : rows.reverse()}</div>;
}
