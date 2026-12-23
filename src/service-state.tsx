import { Icon } from './icons';
import { connectionPhase } from './provider-connection';
import type { ProviderId, ProviderState } from './types';

/** The mark and the words of a state: a green dot, the sign of a new try or an empty circle. */
export function ServiceState({ id, provider }: { id: ProviderId; provider: ProviderState }) {
  const { phase } = provider;
  return <span className={`service-state ${phase}`}>
    {phase === 'unavailable' ? <Icon name="refresh" size={13} /> : <span className="service-dot" />}
    <span>{connectionPhase(id, provider).label}</span>
  </span>;
}
