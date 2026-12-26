import type { ApiConnection, ApiFormat, ModelOption } from './types';

/** A row of the table of services: `Service` in providers/api/services.rs. */
export interface ApiService {
  id: string;
  name: string;
  /** By what else people know it. Empty: nothing. */
  also: string;
  /** The part of the list it stands in. */
  group: string;
  /** Where it answers. `{}` stands for the extra field. */
  address: string;
  /** What it needs besides the key. */
  extra: { label: string; hint: string } | null;
  /** It answers nobody without a key. */
  key: boolean;
  page: string | null;
  /** Its list does not name what may be asked: which name to type. */
  typed: string | null;
}
/** What the app gets from the form: `Draft` in api_connections.rs. */
export interface ApiDraft { id: number | null; service: string; name: string; key: string; extra: string; address: string; format: ApiFormat | null; window: number | null }
/** Where the service was found and what it has: `Place` in api_connections.rs. */
export interface ApiPlace { format: ApiFormat; address: string; near: boolean; models: ModelOption[] }
export type ApiField = 'key' | 'address' | 'extra' | 'format' | 'window' | 'model';
/** `FormError` in api_connections.rs. `field: null`: it is about no field. */
export interface ApiFormError { field: ApiField | null; text: string }
/** What stands in the fields. `format: ''`: the app finds it out. */
export interface Fields { service: string; name: string; key: string; extra: string; address: string; format: ApiFormat | ''; window: string; model: string }

/** An address of one's own: the last row of the table. */
export const CUSTOM = 'custom';
/** The formats of an address of one's own. GigaChat has a way of its own to give access, and one address. */
export const formats: [ApiFormat, string][] = [
  ['openaiChat', 'OpenAI Chat Completions'], ['openaiResponses', 'OpenAI Responses'], ['anthropic', 'Anthropic Messages'],
  ['googleInteractions', 'Google Interactions'], ['googleGenerate', 'Google generateContent'], ['ollama', 'Ollama'], ['cohere', 'Cohere'],
];
export const newFields: Fields = { service: '', name: '', key: '', extra: '', address: '', format: '', window: '', model: '' };

/** A connection of a service that this version does not know is changed like an address of one's own. */
export function serviceOf(services: ApiService[], id: string): ApiService | null {
  return services.find(service => service.id === id) ?? services.find(service => service.id === CUSTOM) ?? null;
}
const usualName = (service: ApiService) => service.id === CUSTOM ? 'Своя модель' : service.name;
/** Another service: what was typed for the one before does not go to it, the key above all. */
export function chooseService(fields: Fields, service: ApiService, before: ApiService | null): Fields {
  const named = fields.name.trim() !== '' && fields.name !== (before && usualName(before));
  return { ...newFields, service: service.id, name: named ? fields.name : usualName(service) };
}
export function fieldsOf({ service, name, extra, address, format, window, model }: ApiConnection): Fields {
  return { service, name, key: '', extra, address, format, window: window === null ? '' : String(window), model: model ?? '' };
}
/** The service has to be asked what it has. Not for a new name of a connection: that is kept even while the service is silent. */
export function asksTheService({ key, address, extra, format }: Fields, saved: ApiConnection | null): boolean {
  return saved === null || key.trim() !== '' || address.trim() !== saved.address || extra.trim() !== saved.extra || format !== saved.format;
}
export function draftOf(fields: Fields, saved: Pick<ApiConnection, 'id'> | null, place: ApiPlace | null): ApiDraft {
  const { service, name, key, extra } = fields;
  return { id: saved?.id ?? null, service, name, key, extra, address: place?.address ?? fields.address, format: place?.format ?? (fields.format || null), window: readWindow(fields.window) ?? null };
}
/** What a command of the form has failed with. The app names the field; a failure on the way to it is only words. */
export function formError(failure: unknown): ApiFormError {
  return typeof failure === 'object' && failure !== null && 'field' in failure ? failure as ApiFormError : { field: null, text: String(failure) };
}
/** The step of the form with the field an error is about. */
export function stepOf(field: ApiField | null, now: 1 | 2): 1 | 2 {
  if (field === null) return now;
  return field === 'model' || field === 'window' ? 2 : 1;
}

/** As in address.rs: without its beginning an address at home is taken for http and any other for https. */
function urlOf(text: string): URL | null {
  const whole = /^[a-z][a-z\d+.-]*:\/\//i.test(text.trim());
  try {
    const url = new URL(whole ? text.trim() : `http://${text.trim()}`);
    if (!whole && placeOf(url) === 'away') url.protocol = 'https:';
    return url.host ? url : null;
  } catch { return null; }
}
/** As `near` in address.rs. The app itself decides what it may send there, this only chooses the words. */
function placeOf({ hostname }: URL): 'here' | 'home' | 'away' {
  if (/^(127\.[\d.]+|0\.0\.0\.0|\[::1\]|(.+\.)?localhost)$/.test(hostname)) return 'here';
  if (/^[\d.]+$/.test(hostname)) return /^(10|192\.168|169\.254|172\.(1[6-9]|2\d|3[01]))\./.test(hostname) ? 'home' : 'away';
  return !hostname.includes('.') && !hostname.startsWith('[') || /\.(local|lan|internal|home\.arpa)$|^\[f([cd]|e[89ab])/.test(hostname) ? 'home' : 'away';
}
/** Where the requests go, as far as it is known from the fields. */
function addressOf(service: ApiService, { address, extra }: Fields): URL | null {
  // Nothing typed yet: a space makes no name of a server, and in the rest of the address it does not matter.
  return urlOf(service.id === CUSTOM ? address : service.address.replace('{}', extra.trim() || ' '));
}
/** The key that is kept is good for this address as well. */
export function sameServer(service: ApiService, fields: Fields, saved: Pick<ApiConnection, 'address'>): boolean {
  const url = addressOf(service, fields);
  return url !== null && url.origin === urlOf(saved.address)?.origin;
}
const PAID_FOR = 'ответы, итоги, сжатие длинного разговора, а при включённом переводе - каждая фраза. Чем длиннее разговор и привязанные чаты, тем дороже ответ.';
/** What one has to know before a connection: where the conversation goes and what is paid for. */
export function whereAndCost(service: ApiService, fields: Fields): string {
  const url = addressOf(service, fields);
  const place = url && placeOf(url);
  if (place === 'here') return 'Модель работает на твоём компьютере: разговор никуда не уходит.';
  if (place === 'home') return 'Модель работает в местной сети: разговор не уходит в интернет.';
  const own = service.id === CUSTOM;
  const where = url ? `на ${url.host}` : own ? 'на этот адрес' : `в ${service.name}`;
  // GigaChat takes pictures only as files, so they never go there.
  return `${service.id === 'gigachat' ? 'Разговор будет' : 'Разговор и снимки экрана будут'} уходить ${where}. Запросы ${own ? 'могут быть платными' : 'платные'}: ${PAID_FOR}`;
}
/** Ollama of this computer has models that work in its cloud. */
export function leavesHome(model: string): boolean { return /.[:-]cloud$/i.test(model.trim()); }

const LEAST_WINDOW = 1024;
const LARGEST_WINDOW = 1_000_000_000;
/** The memory of a model in tokens, as people write it. null: nothing is said. undefined: it cannot be read. */
export function readWindow(text: string): number | null | undefined {
  const plain = text.toLocaleLowerCase('ru').replace(/[\s_']/g, '').replace(/(ток[а-яё]*|tokens?)$/, '').replace(/\.$/, '');
  if (!plain) return null;
  const [, count, unit] = /^(\d+(?:[.,]\d+)?)(k|к|тыс|m|м|млн)$/.exec(plain) ?? [];
  const tokens = unit ? Number(count!.replace(',', '.')) * (/^(k|к|тыс)$/.test(unit) ? 1000 : 1_000_000)
    : /^(\d+|\d{1,3}([.,]\d{3})+)$/.test(plain) ? Number(plain.replace(/[.,]/g, '')) : NaN;
  return tokens >= LEAST_WINDOW && tokens <= LARGEST_WINDOW ? Math.round(tokens) : undefined;
}

/** The models with all these words in their names: in the one for people or in the one the service knows. */
export function findModels(models: ModelOption[], text: string): ModelOption[] {
  const words = text.toLocaleLowerCase('ru').split(/\s+/).filter(Boolean);
  return models.filter(({ id, name }) => { const names = `${name} ${id}`.toLocaleLowerCase('ru'); return words.every(word => names.includes(word)); });
}
/** What goes to the service. A name from the list is known in any letters; anything else goes as it is typed: lists do not name everything. */
export function modelToAsk(text: string, models: ModelOption[]): string {
  const typed = text.trim();
  const same = models.filter(({ id, name }) => [id, name].some(known => known.toLocaleLowerCase('ru') === typed.toLocaleLowerCase('ru')));
  return same.length === 1 ? same[0]!.id : typed;
}
