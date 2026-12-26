# Отдельный сервис для перевода - план работ

> **Для исполнителя:** обязательный навык - superpowers:executing-plans. Шаги отмечаются флажками (`- [ ]`). Каждая задача - сначала падающий тест, потом код.

**Цель:** фразы может переводить не тот сервис, который отвечает. Выбор - строка "Кто переводит" в окне "Модели".

**Устройство:** рядом с `chosen_service` (кто отвечает) появляется `translating_service` (кто переводит). Очередь, паузы, состояния и проверки уже ведутся по каждому сервису отдельно, поэтому работа сводится к тому, чтобы в каждом месте спросить правильную роль. Общими остаются только два правила: сжатие уступает переводу и остановка снимается новым выбором. Их делим по ролям.

**Технологии:** Rust, tokio, Tauri 2; React 19, TypeScript. Новых библиотек нет.

**Замысел:** `docs/superpowers/specs/2026-12-26-translation-service-design.md`. Читать вместе с планом: все слова для человека там.

## Общие требования

- Работать только в рабочей копии. `git commit` и `git push` только по просьбе пользователя, поэтому шагов коммита нет. Номер версии не менять.
- В новых строках только дефис `-` и прямые кавычки. Проверка: `node <основная папка>/artifacts/api-check/marks.mjs .` -> `Чисто`.
- Тексты для человека: на "ты", без рода, короткие. Комментарии в Rust - простые английские предложения, имена тестов - фразы.
- Без нового выбора всё как в 0.14.0. Тесты прежнего поведения меняются только в вызове, не в ожидании.
- В журнал: код сервиса и наши слова.
- Проверки: Rust `cargo test --lib --manifest-path src-tauri/Cargo.toml` -> `test result: ok`; окно `node --test src/*.test.mjs` -> `fail 0`; типы `npx tsc --noEmit -p .` -> пусто; браузер - порт 1421, `npx playwright test` в `tools/browser-check`.

## На что смотреть при проверке

Замысел об этом почти молчит, а человек с этим столкнётся. У каждого пункта есть тест в своей задаче.

1. Список подключений пропал, и новое подключение получило номер прежнего переводчика. Переводить оно не начинает (задача 1).
2. Модель для ответов отклонил её сервис, а пока он думал, человек выбрал другого переводчика. Новый переводчик остаётся (задача 1).
3. Переводчика меняют, пока идёт и ответ, и запрос перевода. Фразы сразу уходят новому, ответа он не ждёт (задача 2).
4. Перевод остановлен отказом своего сервиса, а человек меняет модель для ответов. Перевод не начинает тратить чужие деньги снова (задача 2).
5. Название переводчика в 40 знаков и узкое окно: шапка комнаты не ломается (задача 5).

## Файлы

| Файл | Что меняется |
|---|---|
| `src-tauri/src/core.rs` | поле `translation_provider`, `own_translator`, `forget_gone` |
| `src-tauri/src/lib.rs` | `translating_service`, `put_translator`, `choose_translator`, отмена, остановки, ожидание, проверки, вход |
| `src-tauri/src/translation.rs` | `set_apart`, `goes_first` |
| `src-tauri/src/session.rs` | сжатие ждёт перевод только в общем сервисе |
| `src-tauri/src/api_connections.rs` | `Desk::disconnect` зовёт `forget_gone` |
| `src/translator.ts` (новый) | кто переводит, слова под выбором, слова перед отключением |
| `src/models-dialog.tsx`, `src/service-row.tsx` | строка "Кто переводит", вопрос перед отключением |
| `src/room-language-bar.tsx`, `src/app.tsx` | шапка комнаты |
| `src/types.ts`, `src/styles.css`, `src/testing/entry.tsx` | поле, вид, подставное окно |
| `src/translator.test.mjs` (новый), `tools/browser-check/translator.spec.mjs` (новый) | тесты |
| `README.md` | разделы "Язык и перевод комнаты" и "Модели" |

---

### Задача 1: Настройка и правила выбора

**Файлы:** `core.rs`, `lib.rs`, `api_connections.rs`, тесты в них и в `api_connections_tests.rs`.

**Интерфейс (дальше на него опираются все):**

```rust
// core.rs
/// What stands in `Settings::translation_provider` once that service is gone.
pub const NOBODY_TRANSLATES: &str = "nobody";
Settings { #[serde(default)] pub translation_provider: Option<String> }   // в файле translationProvider
impl Settings {
    pub fn own_translator(&self) -> Option<ProviderId>;   // отдельно выбран и на месте
    pub fn forget_gone(&mut self);                        // пропавший не отвечает и не переводит
}
// lib.rs
fn translating_service(settings: &Settings) -> Option<ProviderId>;
fn put_translator(view: &mut AppState, provider: Option<ProviderId>) -> Result<(), String>;
```

- [ ] **Шаг 1.** Падающие тесты:
  - `core.rs`, `a_translator_of_its_own_outlives_a_restart_and_nobody_takes_its_place`: файл без поля -> `None`; `"claude"` и `"api-1"` с подключением 1 читаются как есть; `"api-7"`, `"future-ai"` и `"nobody"` -> `Some("nobody")`; остальные настройки и отвечающий целы.
  - `lib.rs`, `who_translates_is_who_answers_until_another_one_is_chosen`: таблица из замысла - "тот же", отдельный, "Никто" с отдельным, "Никто" без него, пропавший.
  - `lib.rs`, `the_choice_never_comes_from_the_settings_form`: добавить `translation_provider`.
  - `lib.rs`, `a_model_that_the_client_refuses_...`: за время отказа выбран другой переводчик - `undo_choice` его оставляет.
  - `lib.rs`, `choosing_a_translator`: `put_translator` с пропавшим сервисом -> `GONE`, ничего не изменив; `None` -> "тот же".
  - `api_connections_tests.rs`, `a_disconnected_translator_leaves_nobody_in_its_place`: отдельный переводчик `api-1` отключён -> `nobody`, отвечающий цел; затем стёрты `connections.json` и ключи, новое хранилище даёт подключению номер 1 -> переводит всё равно никто.
- [ ] **Шаг 2.** `cargo test --lib` не собирается: новых имён нет.
- [ ] **Шаг 3.** Код. `forget_gone` зовётся из `Settings::load` и из `Desk::disconnect` вместо двух прежних проверок отвечающего. `keep_choice` копирует поле, `undo_choice` - нет.
- [ ] **Шаг 4.** `cargo test --lib` -> `test result: ok`.

### Задача 2: Очередь, остановки, ожидание, сжатие

**Файлы:** `lib.rs`, `translation.rs`, `session.rs`.

**Интерфейс:**

```rust
// translation.rs
/// Whether translation goes to another service than the answers do.
pub fn set_apart(&mut self, apart: bool);
/// Translation has work in the service that also answers.
pub fn goes_first(&self) -> bool;        // !apart && waiting()
// lib.rs
impl Turns { fn leave(&self, before: &Settings, now: &Settings); }
```

- [ ] **Шаг 1.** Падающие тесты в `turn_tests` (помощник `Talk`: отвечает Claude, работают Claude и Antigravity):
  - `an_answer_leaves_the_translation_of_another_service_alone`: переводит Antigravity; `hold_for_answer(Claude)` - запрос перевода не отменён, следующая фраза уходит.
  - `another_answering_service_does_not_touch_a_translator_of_its_own`: смена отвечающего отменяет его сжатие, но не перевод.
  - `another_translator_takes_the_phrases_during_an_answer`: "тот же" -> Antigravity посреди ответа Claude и запроса перевода: запрос отменён, фраза уходит в Antigravity, пока Claude ещё занят; сжатие Claude не отменено.
  - `a_gone_translator_leaves_the_phrases_missed`: `nobody` -> ожидание без текста, фразы пропущены, `next_translation` пуст для всех; `Продолжить` и `Перевести` ничего не шлют.
  - `a_translator_of_its_own_works_while_nobody_answers`.
  - `only_a_change_of_the_model_in_use_lifts_the_stops`: добавить случай с отдельным переводчиком - модель для ответов снимает остановку сжатия, но не перевода, и наоборот.
  - `translation_waits_for_...`: добавить случай, когда молчит переводчик, а отвечающий работает, и обратный.
  - `a_compression_does_not_wait_for_a_translation_that_goes_elsewhere` (`Api(1)` берёт по одному запросу): сжатие начинается и идёт дальше; пустая попытка не будит перевод.
- [ ] **Шаг 2.** Тесты падают.
- [ ] **Шаг 3.** Код: `apply_links`, `next_translation`, `spawn_translation`, `try_translation_now` спрашивают `translating_service`; `apply_links` зовёт `set_apart(chosen != translating)` и будит циклы, когда отвечающий заработал; `lift_stops` сравнивает роли по отдельности; `next_compaction`, `compaction_may_go_on` и `background_job` смотрят на `goes_first`.
- [ ] **Шаг 4.** `cargo test --lib` -> `test result: ok`.

### Задача 3: Проверки, вход, команда

**Файлы:** `lib.rs`.

**Интерфейс:**

```rust
fn checks_allowed(settings: &Settings, provider: ProviderId, shown: bool) -> bool;
#[tauri::command] fn choose_translator(provider: Option<ProviderId>, ...) -> Result<(), String>;
```

- [ ] **Шаг 1.** Падающие тесты в `close_tests`:
  - `only_transcription_asks_no_service`: добавить - при "Никто" и отдельном Claude проверяется только Claude.
  - `the_login_of_chatgpt_is_renewed_ahead_only_when_it_answers`: добавить - и когда он только переводит.
  - `a_sign_in_chooses_its_service_only_when_nobody_was_chosen`: добавить - вход в сервис переводчика отвечающим его не делает, вход в другой делает.
- [ ] **Шаг 2.** Тесты падают.
- [ ] **Шаг 3.** Код. `choose_translator` - по образцу `select_translation_model`: `save_choice`, отказ только при закрытии окна, `take_choice`, строка журнала `выбор переводит=<код>` или `переводит=тот же`, `show_links`, `wake`. Вписать в `generate_handler!`. Отбор проверок при запуске - через `checks_allowed(.., false)`.
- [ ] **Шаг 4.** `cargo test --lib` -> `test result: ok`, предупреждений сборки нет.

### Задача 4: Правила окна

**Файлы:** создать `src/translator.ts`, `src/translator.test.mjs`; `src/types.ts`.

**Интерфейс:**

```ts
// types.ts: Settings.translationProvider?: ProviderId | 'nobody' | null
export function translatingService(settings: Settings): ProviderId | null;
/** Its service was removed: nobody translates until the person chooses. */
export function translatorGone(settings: Settings): boolean;
/** The service that translates, by name, when it is not the one that answers. */
export function otherTranslator(settings: Settings): string | null;
/** What goes where: the words under the choice. */
export function translationRoute(settings: Settings): string;
/** What stops with this connection, for the question before it is removed. */
export function lossOf(settings: Settings, id: ProviderId): string;
```

- [ ] **Шаг 1.** Тесты Node: по строке на каждую строку трёх таблиц замысла ("что куда уходит", "шапка", "вопрос перед отключением") и слова о плате - есть у DeepSeek, нет у Ollama на своём компьютере и у подписки.
- [ ] **Шаг 2.** `node --test src/translator.test.mjs` падает.
- [ ] **Шаг 3.** Код.
- [ ] **Шаг 4.** `node --test src/*.test.mjs` -> `fail 0`, `npx tsc --noEmit -p .` -> пусто.

### Задача 5: Окно "Модели" и шапка комнаты

**Файлы:** `models-dialog.tsx`, `service-row.tsx`, `room-language-bar.tsx`, `app.tsx`, `styles.css`, `testing/entry.tsx`; создать `tools/browser-check/translator.spec.mjs`.

- [ ] **Шаг 1.** Подставное окно: команда `choose_translator`, поле остаётся при `update_settings`, `disconnect_api` пишет `nobody`, вход в сервис переводчика не делает его отвечающим.
- [ ] **Шаг 2.** Падающие тесты окна:
  - выбор переводчика: команда, список, слова под ним, шапка комнаты; отвечающий не меняется; "Тот же" возвращает всё назад;
  - выбор работает во время расшифровки и ответа; сервис без входа не выбирается, рядом причина;
  - "Никто" и отдельный переводчик: галочка комнаты работает;
  - переводчик отключён: вопрос предупреждает, в шапке "Перевод: выбери, кто переводит", кнопка открывает окно, новый выбор всё чинит;
  - молчит переводчик, а не отвечающий: "Продолжить" есть;
  - имя в 40 знаков, окно 760 и 480 точек: ничего не вылезает за край.
- [ ] **Шаг 3.** Код и вид. Строка "Кто переводит" - после кнопки "Подключить по API", заголовок и список в одной строке, слова под ними.
- [ ] **Шаг 4.** `npx playwright test` -> все прошли. Снимки окна посмотреть глазами.

### Задача 6: README

- [ ] Разделы "Язык и перевод комнаты" ("Кто переводит", "Другой сервис посреди разговора", "Перевод без модели", "Ответ важнее", "Перевод ждёт", "Перевод остановлен", "Расход лимита") и "Модели" (вступление, "Окно", "Никто, только расшифровка", "Модель на своём компьютере", "Изменить и отключить"). Каждое утверждение сверить с кодом.

### Задача 7: Проверка целиком

- [ ] Все тесты в Windows и в Linux (WSL), типы, знаки.
- [ ] Собранное приложение: сценарий `artifacts/api-check/api-check.mjs` как есть, потом новые шаги - отвечает один подставной сервер, переводит другой; ответ идёт дольше перевода и его не останавливает; переводчик отключён, следующая фраза не ушла никуда; выбор пережил перезапуск.
- [ ] Свежая проверка всех изменений одним независимым проверяющим, исправить найденное, повторить тесты.
- [ ] Обновить память о подключениях по API.
