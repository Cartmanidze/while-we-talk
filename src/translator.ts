import { chosenService } from './model-choice.ts';
import { connectionOf, serviceName } from './provider-connection.ts';
import type { ProviderId, Settings } from './types';

/** The translator was removed. Nobody takes its place by itself: the one that answers may be a paid one. */
export function translatorGone(settings: Settings): boolean { return settings.translationProvider === 'nobody'; }
/** Who translates the phrases: `translating_service` in lib.rs. null: nobody. */
export function translatingService(settings: Settings): ProviderId | null {
  const { translationProvider } = settings;
  return translationProvider === 'nobody' ? null : translationProvider ?? chosenService(settings);
}
/** The name of the translator when it is not the one that answers: the talk goes to two places then. */
export function otherTranslator(settings: Settings): string | null {
  const id = translatingService(settings);
  return id === null || id === chosenService(settings) ? null : serviceName(settings, id);
}
/** What goes where, under the choice of the translator. In quotes a name needs no case: an address of one's own is called "Своя модель" until the person renames it. */
export function translationRoute(settings: Settings): string {
  if (translatorGone(settings)) return 'Сервис, который переводил, отключён. Фразы не переводятся, пока не выбран другой.';
  const answering = chosenService(settings);
  const other = otherTranslator(settings);
  const answers = answering && `"${serviceName(settings, answering)}"`;
  const route = other !== null
    ? `Когда в комнате включён перевод, в "${other}" уходит каждая новая фраза и до шести предыдущих. ${answers === null ? 'Отвечать некому.' : `Ответы, итоги и сжатие - в ${answers}.`}`
    : answers === null ? 'Отвечать некому, поэтому фразы не переводятся.' : `Фразы для перевода, ответы, итоги и сжатие уходят в ${answers}.`;
  // The prices are not known here. A model at home costs nothing, and a subscription has a limit and no price.
  const own = settings.translationProvider ? translatingService(settings) : null;
  const paid = own !== null && connectionOf(settings, own)?.near === false;
  return paid ? `${route} Запросы могут быть платными: за час разговора их несколько сотен.` : route;
}
/** What stops with this service, for the question before it is removed. Empty: nothing. */
export function lossOf(settings: Settings, id: ProviderId): string {
  const translates = translatingService(settings) === id;
  if (chosenService(settings) !== id) return translates ? 'Переводить фразы будет некому, пока не выбран другой сервис.' : '';
  if (otherTranslator(settings) !== null) return 'Отвечать будет некому: останутся расшифровка и перевод.';
  return `${translates && settings.translationProvider ? 'Отвечать и переводить' : 'Отвечать'} будет некому: останется только расшифровка.`;
}
