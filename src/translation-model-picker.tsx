import { Icon } from './icons';
import type { ProviderId, ProviderState, RunCommand } from './types';

/** The model that translates speech in one service. The empty choice is its model for answers. */
export function TranslationModelPicker({ id, providerId, provider, selected, locked, run }: {
  id: string; providerId: ProviderId; provider: ProviderState; selected: string | null; locked: boolean; run: RunCommand;
}) {
  // A saved model can leave the catalog: it stays named until another choice replaces it.
  const missing = selected !== null && !provider.models.some(model => model.id === selected) ? selected : null;
  return <div className="connection-model-picker translation-model-picker">
    <label className="model-picker-label" htmlFor={id}>Модель для перевода</label>
    <div className="select-wrap model-select"><select id={id} value={selected ?? ''} disabled={locked || (!provider.models.length && missing === null)}
      onChange={event => void run('select_translation_model', { provider: providerId, modelId: event.target.value || null })}>
      <option value="">Как для ответов</option>
      {missing !== null && <option value={missing} disabled>{`${missing} — нет в каталоге`}</option>}
      {provider.models.map(model => <option value={model.id} key={model.id}>{model.name}</option>)}
    </select><Icon name="chevron" size={15} /></div>
  </div>;
}
