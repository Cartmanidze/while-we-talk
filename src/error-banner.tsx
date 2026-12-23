import { Icon } from './icons';

/** The red bar. `limits` opens the limits of ChatGPT: its link stands right after the words, as OpenAI asks. null: no link. */
export function ErrorBanner({ error, limits, onDismiss }: { error: string | null; limits: (() => void) | null; onDismiss: () => void }) {
  if (!error) return null;
  return <div className="error-banner" role="alert"><span>{error}</span>
    {limits && <button className="text-button" type="button" onClick={limits}>Лимиты ChatGPT</button>}
    <button className="icon-button" type="button" aria-label="Закрыть сообщение об ошибке" onClick={onDismiss}><Icon name="close" size={16} /></button>
  </div>;
}
