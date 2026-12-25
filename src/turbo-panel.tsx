import { useEffect, useState } from 'react';
import { RecognitionCard } from './recognition-card';
import { removalQuestion, turboBlock } from './turbo';
import type { TurboAction, TurboView } from './types';

/** Turbo in the settings of recognition. Its buttons act at once and do not wait for "Сохранить". */
export function TurboPanel({ turbo, onAction, onLicense }: { turbo: TurboView; onAction: (action: TurboAction) => void; onLicense: () => void }) {
  const [asks, setAsks] = useState(false);
  // The question belongs to the state in which it was asked.
  useEffect(() => setAsks(false), [turbo.stage]);
  return <div className="turbo-panel">
    <p className="input-label">Turbo</p>
    <RecognitionCard<TurboAction | 'keep'> label="Turbo" stage={asks ? 'removal' : turbo.stage} view={asks ? removalQuestion : turboBlock(turbo)} locked={turbo.locked} onLink={onLicense}
      onAction={action => {
        setAsks(action === 'remove' && !asks);
        if (action !== 'keep' && (action !== 'remove' || asks)) onAction(action);
      }} />
  </div>;
}
