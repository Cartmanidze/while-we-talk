import { Icon } from './icons';
import { closingWaits, isNewer, updateWords, type UpdateWords } from './update';
import { useSteadyButtons } from './use-steady-buttons';
import type { AppState, UpdateAction } from './types';

type Press = (action: UpdateAction) => void;

/** The text of the update. The percent is no part of the status: a screen reader would read out each of them. */
const Said = ({ text, aloud, percent }: UpdateWords) => <p className={text ? undefined : 'sr-only'}><span role="status">{text || aloud}</span>{percent !== null && `: ${percent}%`}</p>;

/** Above the trash: a newer version, how far it is and what can be done. In the folded panel a sign is left, and it opens the panel. */
export function UpdateNotice({ state, folded, onUnfold, onPress }: { state: AppState; folded: boolean; onUnfold: () => void; onPress: Press }) {
  const { update } = state;
  const shown = isNewer(update);
  const words = updateWords(update);
  const { button, note, percent, text, trouble } = words;
  const { panel, leading, settled } = useSteadyButtons(shown && !folded ? update.stage : undefined);
  if (folded) {
    const label = percent === null ? text || button?.label : `${text}: ${percent}%`;
    return shown && <button className="text-button" type="button" aria-label={label} title={label} onClick={onUnfold}><Icon name="download" size={16} /></button>;
  }
  // Not `disabled`: such a button would lose the focus, and the keyboard would never come to the reason.
  const waits = button?.action === 'restart' ? closingWaits(state) : '';
  const press = () => { if (button && !waits && settled()) onPress(button.action); };
  const line = shown && note && <p className="update-note">{note}</p>;
  return <div {...panel} className={shown ? `update-notice${trouble ? ' trouble' : ''}` : undefined} role={shown ? 'region' : undefined} aria-label={shown ? 'Обновление' : undefined} tabIndex={shown ? -1 : undefined} title={shown && note ? note : undefined}>
    {/* Here without a newer version too: a screen reader reads out changes only in a place it already knows. */}
    <div className={shown && text ? 'update-said' : 'sr-only'}><Said {...(shown ? words : { ...words, text: '', percent: null })} />
      {shown && button?.action === 'cancel' && <button className="icon-button" type="button" ref={leading} aria-label="Отменить загрузку обновления" title={button.label} onClick={press}><Icon name="close" size={15} /></button>}</div>
    {percent !== null && <div className="update-progress" role="progressbar" aria-label="Загрузка обновления" aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent}><span style={{ width: `${percent}%` }} /></div>}
    {trouble && line}
    {shown && button && button.action !== 'cancel' && <button className="button button-secondary" type="button" ref={leading} title={waits || button.title} aria-disabled={Boolean(waits) || undefined} onClick={press}><Icon name="download" size={16} />{button.label}</button>}
    {!trouble && line}
  </div>;
}

/** In the settings: the version of the app and what is known of a newer one. */
export function VersionLine({ state, onPress }: { state: AppState; onPress: Press }) {
  const { update } = state;
  const words = updateWords(update);
  const { button, note, trouble } = words;
  const { panel, leading, settled } = useSteadyButtons(update.stage);
  const waits = button?.action === 'restart' ? closingWaits(state) : '';
  return <div {...panel} className={`version-line${trouble ? ' trouble' : ''}`} role="group" aria-label="Версия приложения" tabIndex={-1}>
    <strong>While We Talk {state.version}</strong>
    <Said {...words} />
    {button && <button className="text-button" type="button" ref={leading} title={waits || button.title} aria-disabled={Boolean(waits) || undefined} onClick={() => { if (!waits && settled()) onPress(button.action); }}>{button.label}</button>}
    {/* The button of a copy that does not replace itself opens the same page. */}
    {!(update.byHand && isNewer(update)) && <button className="text-button" type="button" onClick={() => onPress('news')}>Что нового</button>}
    {note && <p className="update-note">{note}</p>}
  </div>;
}
