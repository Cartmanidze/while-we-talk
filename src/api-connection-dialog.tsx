import { useEffect, useLayoutEffect, useMemo, useRef, useState, type FormEvent, type InputHTMLAttributes, type KeyboardEvent, type ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { asksTheService, chooseService, CUSTOM, draftOf, fieldsOf, findModels, formats, formError, leavesHome, modelToAsk, newFields, readWindow, sameServer, serviceOf, stepOf, whereAndCost } from './api-connections';
import type { ApiFormError, ApiPlace, ApiService, Fields } from './api-connections';
import { Icon } from './icons';
import { connectionOf } from './provider-connection';
import type { ApiCode, ApiConnection, AppState, ModelOption } from './types';

/** The form of a connection by a key, over the window "Модели". `target`: the connection that is changed, or a new one. null: it is closed. */
export function ApiConnectionDialog({ target, state, onConnected, onClose }: { target: ApiCode | 'new' | null; state: AppState; onConnected: (code: ApiCode) => void; onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [services, setServices] = useState<ApiService[]>([]);
  const [failure, setFailure] = useState<string | null>(null);
  const connection = target === null || target === 'new' ? null : connectionOf(state.settings, target);
  const card = connection && state.providers[connection.code];
  const open = target === 'new' || connection !== null;
  useLayoutEffect(() => {
    if (!open) { dialog.current?.close(); return; }
    if (!dialog.current?.open) dialog.current?.showModal();
    invoke<ApiService[]>('api_services').then(setServices, error => setFailure(String(error)));
  }, [open]);
  return <dialog ref={dialog} className="settings-dialog api-dialog" aria-labelledby="api-title" onCancel={onClose} onClose={() => { if (!dialog.current?.open) onClose(); }}>
    <div className="dialog-heading"><h2 id="api-title">{connection ? 'Изменить подключение' : 'Подключить по API'}</h2><button className="icon-button" type="button" aria-label="Закрыть подключение" onClick={onClose}><Icon name="close" /></button></div>
    {/* Made anew each time it opens: what was typed before is gone, the key above all. */}
    {open && services.length > 0 && <ApiForm key={target} services={services} connection={connection} models={card?.models ?? []} refused={card?.phase === 'signedOut' && card.status || null} onConnected={onConnected} onClose={onClose} />}
    {open && !services.length && failure && <p className="error-text" role="alert">{failure}</p>}
  </dialog>;
}

function ApiForm({ services, connection, models, refused, onConnected, onClose }: {
  services: ApiService[]; /** null: a new one. */ connection: ApiConnection | null; /** What is known of its models already. */ models: ModelOption[];
  /** Why the service did not take the key that is kept. */ refused: string | null; onConnected: (code: ApiCode) => void; onClose: () => void;
}) {
  const form = useRef<HTMLFormElement>(null);
  const [fields, setFields] = useState<Fields>(() => connection ? fieldsOf(connection) : newFields);
  /** Where the service was found. null: that is the first step. */
  const [place, setPlace] = useState<ApiPlace | null>(null);
  const [error, setError] = useState<ApiFormError | null>(refused === null ? null : { field: 'key', text: refused });
  const [checking, setChecking] = useState(false);
  /** The question that the app works on. The answer to one that was given up is nobody's. */
  const question = useRef({ goes: false });
  const service = fields.service ? serviceOf(services, fields.service) : null;

  // The keyboard goes to the first field of a step, or to the one that an error is about.
  useEffect(() => form.current?.querySelector<HTMLElement>('select, input')?.focus(), [place]);
  useEffect(() => { if (error?.field) document.getElementById(`api-${error.field}`)?.focus(); }, [error, place]);
  function stop() {
    if (question.current.goes) invoke('cancel_api_check').catch(() => { /* it has ended by itself */ });
    question.current = { goes: false };
  }
  useEffect(() => stop, []);

  async function ask<T>(command: string, args: Record<string, unknown>): Promise<T | null> {
    const mine = { goes: true };
    question.current = mine;
    setError(null); setChecking(true);
    try {
      const answer = await invoke<T>(command, args);
      return mine === question.current ? answer : null;
    } catch (failure) {
      if (mine !== question.current) return null;
      const error = formError(failure);
      if (stepOf(error.field, place ? 2 : 1) === 1) setPlace(null);
      setError(error);
      return null;
    } finally {
      mine.goes = false;
      if (mine === question.current) setChecking(false);
    }
  }
  function change(change: Partial<Fields>) {
    setFields({ ...fields, ...change });
    if (error && (error.field === null || error.field in change)) setError(null);
  }
  async function goOn(event: FormEvent) {
    event.preventDefault();
    if (checking) return;
    if (place) {
      if (readWindow(fields.window) === undefined) return setError({ field: 'window', text: 'Впиши число от 1024 или оставь поле пустым' });
      const code = await ask<ApiCode>('connect_api', { draft: draftOf(fields, connection, place), model: modelToAsk(fields.model, place.models) });
      if (code) onConnected(code);
    } else if (connection && !asksTheService(fields, connection)) {
      setError(null);
      setPlace({ format: connection.format, address: connection.address, near: connection.near, models });
    } else {
      const found = await ask<ApiPlace>('look_up_api', { draft: draftOf(fields, connection, null) });
      if (found) setPlace(found);
    }
  }
  function openPage() { invoke('open_api_page', { service: service?.id }).catch(failure => setError({ field: null, text: String(failure) })); }

  /** The name of a field, the field, what is wrong with it and what helps to fill it. */
  function around(field: keyof Fields, label: string, input: (attributes: { id: string; 'aria-describedby': string; 'aria-invalid'?: true }) => ReactNode, note?: ReactNode) {
    const wrong = error?.field === field ? error.text : null;
    return <div className="api-field">
      <label className="input-label" htmlFor={`api-${field}`}>{label}</label>
      {input({ id: `api-${field}`, 'aria-describedby': `api-${field}-note`, ...(wrong !== null && { 'aria-invalid': true }) })}
      <div id={`api-${field}-note`}>{wrong !== null && <p className="field-note error-text" role="alert">{wrong}</p>}{note && <p className="field-note">{note}</p>}</div>
    </div>;
  }
  const typed = (field: 'name' | 'key' | 'extra' | 'address' | 'window', label: string, note?: ReactNode, more: InputHTMLAttributes<HTMLInputElement> = {}) => around(field, label, attributes =>
    <input className="path-input" type="text" autoComplete="off" spellCheck={false} readOnly={checking} value={fields[field]} onChange={event => change({ [field]: event.target.value })} {...attributes} {...more} />, note);

  const own = service?.id === CUSTOM;
  const keepsKey = service !== null && connection !== null && connection.keyed && sameServer(service, fields, connection);
  const first = <>
    {connection ? <p className="api-service">Сервис: {service?.name}</p> : around('service', 'Сервис', attributes => <div className="select-wrap">
      <select value={fields.service} disabled={checking} {...attributes} onChange={event => { setFields(chooseService(fields, serviceOf(services, event.target.value)!, service)); setError(null); }}>
        <option value="" disabled>Выбери сервис</option>
        {[...new Set(services.map(({ group }) => group))].map(group => <optgroup label={group} key={group}>
          {services.filter(service => service.group === group).map(({ id, name, also }) => <option value={id} key={id}>{also ? `${name} (${also})` : name}</option>)}
        </optgroup>)}
      </select><Icon name="chevron" size={15} /></div>)}
    {service && <>
      {own && typed('address', 'Адрес', 'Из инструкции сервиса. Например, https://api.example.com/v1', { inputMode: 'url' })}
      {typed('key', 'Ключ', service.key ? undefined : 'Оставь пустым, если ключ не нужен.', { type: 'password', autoComplete: 'new-password', placeholder: keepsKey ? 'Ключ сохранён' : undefined })}
      {service.page && <button className="text-button api-page" type="button" onClick={openPage}>Где взять ключ</button>}
      {service.extra && typed('extra', service.extra.label, service.extra.hint)}
      {own && around('format', 'Формат', attributes => <div className="select-wrap">
        <select value={fields.format} disabled={checking} {...attributes} onChange={event => change({ format: event.target.value as Fields['format'] })}>
          <option value="">Определить автоматически</option>
          {formats.map(([format, title]) => <option value={format} key={format}>{title}</option>)}
        </select><Icon name="chevron" size={15} /></div>)}
      {typed('name', 'Название', undefined, { className: 'path-input api-words', maxLength: 40, spellCheck: undefined })}
      <p className="api-cost">{whereAndCost(service, fields)}</p>
    </>}
  </>;

  const last = connection ? 'Сохранить' : 'Подключить';
  function second(service: ApiService, place: ApiPlace) {
    const model = modelToAsk(fields.model, place.models);
    const asks = asksTheService(fields, connection) || model !== connection?.model;
    const known = service.typed ?? (place.near ? 'Программа не показала ни одной модели. Скачай модель в ней самой или впиши имя целиком.' : 'Сервис не дал списка моделей. Впиши имя целиком, как в его инструкции.');
    return <>
      {own && <p className="api-service">Сервер отвечает в формате {formats.find(([format]) => format === place.format)?.[1]}.</p>}
      {around('model', 'Модель', attributes => <ModelField attributes={attributes} value={fields.model} models={place.models} locked={checking} onChange={model => change({ model })} />,
        place.models.length ? 'Нет нужной модели? Впиши её имя целиком.' : known)}
      {place.near && leavesHome(model) && <p className="api-cost">Эта модель работает в облаке Ollama: разговор будет уходить туда.</p>}
      {!service.key && typed('window', 'Память модели, в токенах', 'Сколько текста модель видит за раз. Оставь пустым, если не знаешь.', { inputMode: 'numeric' })}
      {asks && <p className="api-cost">По кнопке "{last}" модель получит один короткий вопрос: так проверяется {fields.key.trim() || keepsKey ? 'ключ' : 'связь'}.
        {place.near && ' Если модель ещё не загружена в память, это может занять несколько минут.'}</p>}
    </>;
  }
  return <form ref={form} className="api-form" autoComplete="off" noValidate onSubmit={event => void goOn(event)}>
    {place && service ? second(service, place) : first}
    {error?.field === null && <p className="dialog-warning" role="alert">{error.text}</p>}
    <div className="api-actions">
      {checking ? <button className="button button-secondary" type="button" onClick={() => { stop(); setChecking(false); }}>Отмена</button>
        : place ? <button className="button button-secondary" type="button" onClick={() => { setPlace(null); setError(null); }}>Назад</button>
          : <button className="button button-secondary" type="button" onClick={onClose}>Отмена</button>}
      <button className="button button-primary" type="submit" aria-disabled={checking || undefined}>{place ? checking ? 'Проверяю...' : last : checking ? 'Ищу модели...' : 'Дальше'}</button>
    </div>
  </form>;
}

/** The name of a model with the list of the service under it: the list is searched, and a name that it does not have is taken as well. */
function ModelField({ attributes, value, models, locked, onChange }: { attributes: { id: string }; value: string; models: ModelOption[]; locked: boolean; onChange: (model: string) => void }) {
  /** What was typed. A model that is taken from the list leaves the list as it was. */
  const [query, setQuery] = useState('');
  /** The place in the list that the keyboard is on. */
  const [active, setActive] = useState<number | null>(null);
  const list = useRef<HTMLUListElement>(null);
  const found = useMemo(() => findModels(models, query), [models, query]);
  const chosen = modelToAsk(value, models);
  useEffect(() => { list.current?.querySelector('.active, [aria-selected="true"]')?.scrollIntoView({ block: 'nearest' }); }, [active, found]);
  function take(id: string) { onChange(id); setActive(null); }
  function onKey(event: KeyboardEvent) {
    if (locked || !found.length) return;
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      const step = event.key === 'ArrowDown' ? 1 : -1;
      // From the field down to the first one and up to the last one, and round at the ends.
      setActive(((active ?? (step > 0 ? -1 : found.length)) + step + found.length) % found.length);
    } else if (event.key === 'Enter' && active !== null) { event.preventDefault(); take(found[active]!.id); }
  }
  return <>
    <input className="path-input" type="text" role="combobox" autoComplete="off" spellCheck={false} aria-autocomplete="list" aria-expanded={found.length > 0} aria-controls="api-models" aria-activedescendant={active === null ? undefined : `api-model-${active}`}
      readOnly={locked} value={value} placeholder={models.length ? 'Название или часть названия' : undefined} onChange={event => { onChange(event.target.value); setQuery(event.target.value); setActive(null); }} onKeyDown={onKey} {...attributes} />
    {found.length > 0 ? <ul ref={list} id="api-models" className="api-models" role="listbox" aria-label="Модели сервиса">
      {found.map(({ id, name }, place) => <li key={id} id={`api-model-${place}`} role="option" aria-selected={id === chosen} className={place === active ? 'active' : undefined}
        // The keyboard stays in the field.
        onMouseDown={event => event.preventDefault()} onClick={() => { if (!locked) take(id); }}><span>{name}</span>{name !== id && <span className="api-model-id">{id}</span>}</li>)}
    </ul> : models.length > 0 && <p className="api-models-none" role="status">В списке такой модели нет. Её можно подключить, если имя вписано целиком.</p>}
  </>;
}
