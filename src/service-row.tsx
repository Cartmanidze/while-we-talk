import { useState, type KeyboardEvent, type ReactNode } from 'react';
import { commandPending } from './command-pending';
import { Icon } from './icons';
import { chosenService, currentModel, NOBODY, translationModel } from './model-choice';
import { ModelPicker } from './model-picker';
import { canCheckNow, connectionOf, connectionPhase, serviceName } from './provider-connection';
import { ServiceState } from './service-state';
import { lossOf } from './translator';
import type { ApiCode, ApiConnection, AppState, ProviderId, ProviderState, RunCommand } from './types';

interface RowProps { state: AppState; connected: boolean; pending: Set<string>; run: RunCommand }

/** A browser chooses a circle by an arrow at once, and the service on the way would get the next answer and the phrases to translate.
 * As in the quick list, the arrows only walk here, and Enter chooses. A space does it by itself. */
function walk(event: KeyboardEvent<HTMLInputElement>) {
  if (event.ctrlKey || event.altKey || event.metaKey) return;
  const circle = event.currentTarget;
  const step = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[event.key];
  if (step) {
    event.preventDefault();
    const circles = [...circle.closest('[role="radiogroup"]')!.querySelectorAll<HTMLInputElement>('input[type="radio"]:enabled')];
    circles.at((circles.indexOf(circle) + step) % circles.length)!.focus();
  } else if (event.key === 'Enter') circle.click();
}
/** The circle that says who answers. The words beside it may be pressed too. `id`: null is nobody. */
export function AnswerChoice({ id, state, connected, pending, run, children }: RowProps & { id: ProviderId | null; children: ReactNode }) {
  const name = `answering-${id ?? 'nobody'}`;
  const closed = !connected || state.busy || state.summaryBusy || (id !== null && !connectionPhase(id, state.providers[id]).canChoose);
  return <label className="service-choice">
    <input type="radio" name="answering" aria-labelledby={name} aria-describedby={`${name}-state`} checked={chosenService(state.settings) === id} disabled={closed} onKeyDown={walk}
      // `run` drops a second choice while one is being saved. A disabled circle would lose the focus, and the arrows with it.
      aria-disabled={pending.has('choose_service') || undefined} onChange={() => void run('choose_service', { provider: id, modelId: null })} />
    <span><span id={name} className="service-name">{id === null ? NOBODY : serviceName(state.settings, id)}</span><span id={`${name}-state`} className="service-note" role="status">{children}</span></span>
  </label>;
}

/** A word of the person that a limit is set where the app cannot look. */
function Confirmation({ label, locked, onConfirm }: { label: string; locked: boolean; onConfirm: () => void }) {
  return <label className="budget-confirmation"><input type="checkbox" checked={false} disabled={locked} onChange={event => { if (event.target.checked) onConfirm(); }} /><span>{label}</span></label>;
}

/** What answers may spend. ChatGPT: the person checks its limit once after a login. */
function ChatGptLimit({ provider, locked, run }: { provider: ProviderState; locked: boolean; run: RunCommand }) {
  if (provider.budgetConfirmed) return <p className="confirmed-limit"><Icon name="shield" size={15} />Лимит 30% проверен, платные кредиты выключены.</p>;
  if (!provider.connected) return <p>После входа понадобится один раз проверить лимит в настройках ChatGPT.</p>;
  return <><p>Ответы расходуют подписку ChatGPT. Поставь в её настройках лимит 30% для приложения {provider.appName ?? 'While We Talk'} и выключи платные кредиты.</p>
    <Confirmation label="Лимит приложения 30%, платные кредиты выключены" locked={locked} onConfirm={() => void run('confirm_budget', { percent: 30 })} /></>;
}

/** The paid use of Claude beyond the subscription. Claude Code reports it at each check; the person ticks the box
 * only where its word is not enough: it said nothing, or a request was paid for although it calls the paid use off. */
function ClaudePaidUse({ provider, locked, run }: { provider: ProviderState; locked: boolean; run: RunCommand }) {
  const confirmation = <Confirmation label="Доплата выключена" locked={locked} onConfirm={() => void run('confirm_claude_subscription')} />;
  // What is on and what to do about it stands in the reason above.
  if (provider.phase === 'extraUsage') return provider.overageSeen ? confirmation : <p>Пока доплата включена, приложение не отправляет запросы к Claude: ответ может стоить денег сверх подписки.</p>;
  if (provider.budgetConfirmed) return <p className="confirmed-limit"><Icon name="shield" size={15} />{provider.extraUsage === 'off' ? 'Claude Code проверил: доплата сверх подписки выключена.' : 'Доплата сверх подписки выключена.'}</p>;
  if (!provider.connected) return <p>После входа приложение само проверит, выключена ли доплата сверх подписки.</p>;
  return <><p>Claude Code не сообщил, выключена ли доплата сверх подписки. Выключи Extra usage в настройках Claude.</p>{confirmation}</>;
}

/** "Отключить" erases the key, so it asks first. The keyboard waits at "Оставить": a key held for too long presses once more. */
function Disconnect({ connection, loss, locked, going, onConfirm }: { connection: ApiConnection; /** What stops with it. */ loss: string; locked: boolean; going: boolean; onConfirm: () => void }) {
  /** null: not asked yet. After "Оставить" the keyboard goes back to where it was. */
  const [asked, setAsked] = useState<boolean | null>(null);
  if (!asked) return <button className="text-button" type="button" autoFocus={asked === false} disabled={locked} onClick={() => setAsked(true)}>Отключить</button>;
  return <div className="disconnect-question" role="group" aria-label={`Отключить "${connection.name}"?`}
    onKeyDown={event => { if (event.key === 'Escape') { event.preventDefault(); setAsked(false); } }}>
    <p>{connection.keyed ? 'Ключ сотрётся с этого компьютера.' : 'Приложение забудет это подключение.'}{loss && ` ${loss}`}</p>
    <button className="button button-primary" type="button" disabled={locked} onClick={onConfirm}>{going ? 'Отключаю...' : 'Отключить'}</button>
    <button autoFocus className="text-button" type="button" disabled={going} onClick={() => setAsked(false)}>Оставить</button>
  </div>;
}

/** One service of the window «Модели»: who answers, how the service is, its model or the one thing it lacks, and what is behind the arrow. */
export function ServiceRow({ id, state, connected, pending, run, expanded, onExpand, onPrograms, onConnection }: RowProps & {
  id: ProviderId; expanded: boolean; onExpand: (expanded: boolean) => void; onPrograms: () => void; /** The form of this connection. */ onConnection: (id: ApiCode) => void;
}) {
  const provider = state.providers[id];
  const { models } = provider;
  const name = serviceName(state.settings, id);
  /** null: a subscription. */
  const connection = connectionOf(state.settings, id);
  const details = `service-details-${id}`;
  // Signed in, or not known to be signed out: the models are offered. In the other states something is missing first.
  const { canChoose: offersModels } = connectionPhase(id, provider);
  const locked = !connected || state.busy || state.summaryBusy;
  const disconnecting = commandPending(pending, 'disconnect_api', id);
  // A sign-in that is open or a change of the connection: nothing else is changed meanwhile.
  const changing = locked || provider.loading || provider.authPending || disconnecting;
  const modelLocked = changing || commandPending(pending, 'select_model', id);
  const loginLocked = changing || (id === 'chatgpt' ? pending.has('connect_chatgpt') || pending.has('sign_out_chatgpt') : commandPending(pending, 'connect_provider', id));
  function connect(otherAccount = false) {
    onExpand(true);
    if (id === 'chatgpt') void run('connect_chatgpt', { otherAccount }); else void run('connect_provider', { provider: id });
  }
  const link = (words: string, onClick: () => void, disabled = false) => <button className="text-button" type="button" disabled={disabled} onClick={onClick}>{words}</button>;
  const openLimits = () => void run('open_provider_usage', { provider: id });
  return <section className={`service-row${chosenService(state.settings) === id ? ' selected' : ''}`} aria-labelledby={`answering-${id}`}>
    <AnswerChoice id={id} state={state} connected={connected} pending={pending} run={run}>
      <ServiceState id={id} provider={provider} />{provider.status && <span className="service-reason">{provider.status}</span>}
    </AnswerChoice>
    <div className="service-action">
      {offersModels ? <ModelPicker id={`model-${id}`} label={`Модель ${name}`} models={models} chosen={currentModel(state, id)} none={provider.loading ? 'Загружаю модели…' : models.length ? 'Выбери модель' : 'Пока нет моделей'} locked={modelLocked} onChoose={modelId => void run('select_model', { provider: id, modelId })} />
        : connection ? <button className="button button-secondary" type="button" disabled={changing} onClick={() => onConnection(connection.code)}>{provider.phase === 'signedOut' ? 'Заменить ключ' : 'Изменить'}</button>
        : provider.phase === 'auth' ? <button className="button button-secondary" type="button" disabled={!connected || commandPending(pending, 'cancel_provider_login', id)} onClick={() => void run('cancel_provider_login', { provider: id })}>Отменить</button>
          : provider.phase === 'missing' ? <button className="button button-secondary" type="button" onClick={onPrograms}>Указать программу</button>
            : <button className="button button-secondary" type="button" disabled={loginLocked} onClick={() => connect()}>{id === 'chatgpt' ? 'Продолжить с ChatGPT' : 'Войти'}</button>}
    </div>
    <button className="icon-button service-more" type="button" aria-expanded={expanded} aria-controls={expanded ? details : undefined} aria-label={`Подробнее: ${name}`} onClick={() => onExpand(!expanded)}><Icon name="chevron" size={17} /></button>
    {expanded && <div id={details} className="service-details">
      {offersModels && <div className="translation-choice"><label htmlFor={`translation-model-${id}`}>Модель для перевода</label>
        <ModelPicker id={`translation-model-${id}`} models={models} chosen={translationModel(state.settings, id)} none="Та же" optional locked={modelLocked || commandPending(pending, 'select_translation_model', id)} onChoose={modelId => void run('select_translation_model', { provider: id, modelId })} /></div>}
      {id === 'chatgpt' && provider.account && <p>Аккаунт: {provider.account}</p>}
      {id === 'chatgpt' && <ChatGptLimit provider={provider} locked={changing || pending.has('confirm_budget')} run={run} />}
      {id === 'claude' && <ClaudePaidUse provider={provider} locked={changing || pending.has('confirm_claude_subscription')} run={run} />}
      {id === 'antigravity' && <p>While We Talk запрашивает ответы без дополнительных кредитов Antigravity.</p>}
      {connection && <p>{connection.about}</p>}
      <div className="service-links">
        {id === 'chatgpt' && link('Лимиты ChatGPT', openLimits)}
        {id === 'claude' && link('Лимиты Claude', openLimits)}
        {link('Проверить сейчас', () => void run('refresh_models', { provider: id }), locked || disconnecting || !canCheckNow(id, provider) || commandPending(pending, 'refresh_models', id))}
        {connection && <>
          {link('Изменить', () => onConnection(connection.code), changing)}
          {connection.page && link('Ключи и расходы', () => void run('open_api_page', { service: connection.service }))}
          <Disconnect connection={connection} loss={lossOf(state.settings, id)} locked={changing} going={disconnecting} onConfirm={() => void run('disconnect_api', { provider: id })} />
        </>}
        {(id === 'chatgpt' ? provider.registered && !provider.authPending : id === 'claude' && offersModels) && link('Войти другим аккаунтом', () => connect(true), loginLocked)}
        {id === 'chatgpt' && provider.connected && !provider.authPending && link('Выйти', () => void run('sign_out_chatgpt'), loginLocked)}
      </div>
    </div>}
  </section>;
}
