import { openFirst } from './closed-list';
import { Icon } from './icons';
import type { ProviderState } from './types';

/** A plain list of the models of one service. Long catalogs are searched in the quick list. */
export function ModelPicker({ id, label, models, chosen, none, optional = false, locked, onChoose }: {
  id: string; /** The name of the list, when no words beside it give one. */ label?: string; models: ProviderState['models']; chosen: string | null;
  /** What the list says while no model is chosen. */ none: string; /** «No model» is a choice too. */ optional?: boolean;
  locked: boolean; onChoose: (model: string | null) => void;
}) {
  const listed = models.some(model => model.id === chosen);
  // Without a catalog there is nothing to choose, but a choice of its own may still be given up.
  const empty = !models.length && !(optional && chosen !== null);
  return <div className="select-wrap"><select id={id} aria-label={label} value={chosen ?? ''} disabled={locked || empty} onKeyDown={openFirst} onChange={event => onChoose(event.target.value || null)}>
    {(optional || chosen === null) && <option value="" disabled={!optional}>{none}</option>}
    {/* A saved model stays named until another choice replaces it. */}
    {chosen !== null && !listed && <option value={chosen} disabled={models.length > 0}>{models.length ? `${chosen} — нет в каталоге` : chosen}</option>}
    {models.map(model => <option value={model.id} key={model.id}>{model.name}</option>)}
  </select><Icon name="chevron" size={15} /></div>;
}
