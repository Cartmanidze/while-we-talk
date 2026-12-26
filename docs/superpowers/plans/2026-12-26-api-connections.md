# Подключение ИИ по API - план работ

> **Для исполнителя:** обязательный навык - superpowers:executing-plans. Шаги отмечаются флажками (`- [ ]`). Каждая задача - сначала падающий тест, потом код.

**Цель:** к трём подпискам добавить любое число подключений по ключу: восемь форматов API, готовый список сервисов и свой адрес.

**Устройство:** каждый формат - модуль из двух чистых функций: собрать запрос и прочитать кусок ответа. Сеть, пределы, отмена и повторы общие, в одном клиенте. `ProviderId` получает вариант `Api(номер)`, а места на три сервиса становятся таблицами, поэтому паузы, перевод, сжатие и счёт длины работают без переделки. Список подключений живёт в `Settings.connections`, на диске - отдельный файл, ключи - отдельные зашифрованные файлы.

**Технологии:** Rust, tokio, reqwest 0.12 (rustls), serde_json, Tauri 2; React 19, TypeScript. Новых библиотек нет.

**Замысел:** `docs/superpowers/specs/2026-12-26-api-connections-design.md`. Читать вместе с планом: слова для человека, таблица ошибок и список сервисов там.

## Общие требования

- Работать только в рабочей копии. `git commit` и `git push` только по просьбе пользователя, поэтому шагов коммита нет. Номер версии не менять.
- В новых строках только дефис `-` и прямые кавычки. Проверка: `node <scratchpad>/marks.mjs .` -> `Чисто`.
- Тексты для человека: на "ты", без рода, короткие. Комментарии в Rust - простые английские предложения, имена тестов - фразы.
- Ключ, адрес, лишнее поле и слова сервиса не попадают в журнал. В журнал: `api-3`, номер сервиса из таблицы, формат, код ответа, наши слова.
- `store: false` в OpenAI Responses и Google Interactions шлётся всегда и не отбрасывается при повторе.
- Пределы: молчание 90 с (рядом 300 с), весь запрос 300 с (рядом 900 с), проверка 30 с, ответ до 4 МБ и 200 000 байт текста. "Рядом" - свой компьютер или домашняя сеть.
- Проверки: Rust `cargo test --lib --manifest-path src-tauri/Cargo.toml` -> `test result: ok`; окно `node --test src/*.test.mjs` -> `fail 0`; типы `npx tsc --noEmit -p .` -> пусто; браузер - порт 1421, `npx playwright test` в `tools/browser-check`.

## На что смотреть при проверке

Замысел об этом молчит, а человек с этим столкнётся. У каждого пункта есть тест в своей задаче.

1. Ключ вставлен с пробелами, переносом строки, кавычками или словом `Bearer`. Приложение берёт сам ключ (задача 1).
2. Модель пишет размышления прямо в тексте: `<think>...</think>`. В ответ и в перевод они не попадают (задача 2).
3. Сервис отвечает целиком, хотя просили по частям. Ответ показан (задача 5).
4. По адресу отвечает не API, а страница: неверный адрес, вход в сеть гостиницы. Сказано "По этому адресу отвечает не API", а не "поток оборвался" (задача 5).
5. Подключение отключили, пока шёл его перевод, сжатие или проверка. Поздний ответ ничего не меняет и не роняет (задача 7).

## Файлы

| Файл | За что отвечает |
|---|---|
| `src-tauri/src/providers/api.rs` | клиент одного подключения: проверка, вопрос, повторы, отмена |
| `providers/api/services.rs` | таблица готовых сервисов |
| `providers/api/address.rs` | свой адрес, "рядом или далеко", чистка ключа |
| `providers/api/stream.rs` | куски ответа -> текст, счёт, конец |
| `providers/api/openai.rs`, `anthropic.rs`, `google.rs`, `ollama.rs`, `cohere.rs` | запрос и событие каждого формата (GigaChat говорит как OpenAI) |
| `providers/api/gigachat.rs` | пропуск на 30 минут, вид доступа |
| `providers/api/models.rs` | списки моделей всех видов |
| `providers/api/refusal.rs` | отказ сервиса -> `Failure` |
| `providers/api/net.rs` | сетевые клиенты: далеко, рядом, GigaChat |
| `providers/api/store.rs` | `connections.json` и ключи |
| `providers/api/fake_api.rs` | подставной сервер для тестов |
| `src-tauri/src/api_connections.rs` | команды окна: таблица, поиск моделей, подключить, изменить, отключить |
| `src/api-connections.ts` | чистые правила формы и строки |
| `src/api-connection-dialog.tsx` | форма в два шага и вопрос перед отключением |

Меняются: `providers.rs`, `providers/failure.rs`, `providers/secret_file.rs`, `connection.rs`, `core.rs`, `session.rs`, `compaction.rs`, `system_network.rs`, `lib.rs`; в окне `types.ts`, `provider-connection.ts`, `model-choice.ts`, `room-helpers.ts`, `command-pending.ts`, `service-row.tsx`, `service-state.tsx`, `models-dialog.tsx`, `model-list.tsx`, `app.tsx`, `styles.css`, `testing/entry.tsx`.

---

### Задача 1: Таблица сервисов, адрес и ключ

**Файлы:** создать `providers/api.rs` (пока только типы), `providers/api/services.rs`, `providers/api/address.rs`; подключить модуль в `providers.rs`.

**Интерфейс:**
- `pub enum Format { OpenaiChat, OpenaiResponses, Anthropic, GoogleInteractions, GoogleGenerate, Ollama, Cohere, Gigachat }`, в JSON - `openaiChat` и так далее; `Format::title(self) -> &'static str`.
- `pub struct Service { id, name, group: Group, format, address, extra: Option<Extra>, key: bool, page: Option<&'static str>, window: Option<usize>, lists: &'static [&'static str], calm: &'static [&'static str], longest: Option<u32>, usage: bool }`. `{}` в `address` и `lists` заменяется лишним полем. `lists`: путь без `/` в начале - от адреса, с `/` - от корня сервера; пусто - списка нет. `calm` - поля, которые просят думать меньше, по порядку попыток, каждое записано как JSON.
- `services::all() -> &'static [Service]`, `services::find(id) -> Option<&'static Service>`; свой адрес - сервис с номером `custom`.
- `address::own(text) -> Result<Own, String>`, `Own { base: String, hint: Option<Format> }`; `address::near(&Url) -> bool`; `address::key(text) -> Result<String, String>`.

- [ ] Тест `every_service_of_the_table_is_whole`: номера разные, адрес разбирается и шифрован (кроме "На этом компьютере"), каждое `calm` - верный JSON-объект, `{}` есть тогда и только тогда, когда есть `extra`, страница ключей - `https://`, части идут в порядке замысла, всего 3 + 3 + 12 + 17 + 1.
- [ ] Тест `an_address_from_somebody_elses_instructions_is_cut_to_its_base`: `https://api.x.com/v1/chat/completions` -> `https://api.x.com/v1`, `OpenaiChat`; `/v1/responses` -> `OpenaiResponses`; `https://p.ru/anthropic/v1/messages` -> `https://p.ru/anthropic`, `Anthropic`; `http://localhost:11434/api/chat` -> `http://localhost:11434`, `Ollama`; `/v2/chat` -> `Cohere`; `/v1beta/interactions` -> `GoogleInteractions`; `/v1beta/models/m:streamGenerateContent?alt=sse` -> `/v1beta`, `GoogleGenerate`; `/v1/models` -> `/v1`, без подсказки; `api.x.com/v1` -> `https://`; `192.168.1.5:1234/v1`, `localhost:8080`, `nas:8080`, `box.local` -> `http://`.
- [ ] Тест `a_far_address_without_encryption_is_refused`: `http://api.x.com`, `http://8.8.8.8`, `http://172.32.0.1`; отказ и для `ftp://`, для имени с паролем в адресе, для пустого. Рядом: `127.0.0.1`, `[::1]`, `10.*`, `172.16-31.*`, `192.168.*`, `169.254.*`, `fd00::/8`, `fe80::/10`, имя без точки, концы `.local`, `.lan`, `.home.arpa`, `.internal`, `.localhost`.
- [ ] Тест `a_key_is_taken_out_of_what_was_pasted`: `"  Bearer sk-1\n"`, `"\"sk-1\""`, `Authorization: Bearer sk-1`, `sk-\n1` -> `sk-1`; кириллица внутри и пустота - отказ словами, без самого ключа в тексте.
- [ ] Код, тесты зелёные.

### Задача 2: Запросы и чтение ответов восьми форматов

**Файлы:** создать `stream.rs`, `openai.rs`, `anthropic.rs`, `google.rs`, `ollama.rs`, `cohere.rs`.

**Интерфейс:**
- `pub struct Ask<'a> { model, instructions, prompt, images: &'a [String], window: Option<usize>, longest: Option<u32>, usage: bool, keep_window: bool }`.
- Каждый формат: `fn call(ask: &Ask) -> (String, Value)` - путь от адреса и тело; `fn step(event: &Value) -> Result<Step, Failure>`; `Step { text: String, usage: Option<Value>, finished: bool, closed: bool }`.
- `stream::Reader::new(format)`, `push(&mut self, &[u8]) -> Result<Vec<String>, Failure>`, `finished()`, `closed()`, `finish(self) -> Result<(String, Value), Failure>`. Счёт приводится к именам `input_tokens`, `output_tokens`.

- [ ] Тест `the_request_of_each_format_is_the_one_from_its_documents`: по одному полному телу и пути на формат, со снимком (кроме GigaChat). Обязательно: `stream:true`; `store:false` у Responses и Interactions; `max_tokens` у Anthropic; у Ollama `options.num_ctx` из `window` и `truncate:false`; имя модели Google в пути закодировано (`models/a%2Fb`); нет `temperature`, `top_p`, `top_k`.
- [ ] Тест `each_answer_is_read_from_pieces_cut_anywhere`: поток каждого формата по одному байту, русский текст, строки-комментарии, `\r\n`, рассуждения отдельными полями (`reasoning_content`, `reasoning`, `thinking_delta`, `thought:true`, `message.thinking`, куски-списки Mistral) -> только ответ и счёт.
- [ ] Тест `an_answer_is_whole_only_when_the_service_says_so`: поток без признака конца - `Unavailable`; `finish_reason: length`, `max_tokens`, `MAX_TOKENS`, `done_reason: length` - `Refused` со словами о пределе длины; фильтр (`content_filter`, `refusal`, `SAFETY`, `blockReason`) - `Refused`; ошибка внутри потока каждого формата - отказ по её виду.
- [ ] Тест `thoughts_written_into_the_text_are_left_out`: `<think>a</think>\n\nОтвет` по байту -> `Ответ`; `<think>` не в начале остаётся; незакрытое `<think>` - ответа нет.
- [ ] Тест `an_answer_that_came_whole_is_read_too`: тело без потока каждого формата через `Reader::whole(&Value)`.
- [ ] Код, тесты зелёные.

### Задача 3: Списки моделей

**Файлы:** создать `models.rs`; в `providers.rs` у `ModelOption` новое поле `pictures: Option<bool>` (`#[serde(default)]`).

**Интерфейс:** `models::read(format: Option<Format>, body: &Value) -> Option<(Format, Vec<ModelOption>)>`: `None` - это не список моделей. Без формата узнаёт его по виду списка. `models::ollama_details(body: &Value) -> Details { window, own_window, pictures, text }`.

- [ ] Тест `the_lists_of_the_services_are_read`: по образцу каждого вида (OpenAI, OpenRouter, Groq, Mistral, vLLM, DeepInfra, Hugging Face, Novita, Vercel, LM Studio `/api/v1/models`, Cloudflare `result`, Anthropic, Google, Ollama, Cohere, GigaChat, Yandex `gpt://папка/имя/latest`): имя, память числом и строкой, наименьшая из `providers[]`, снимки да, нет, неизвестно.
- [ ] Тест `models_that_do_not_write_text_are_left_out`: по `output_modalities`, `type`, `supportedGenerationMethods`, `endpoints`, части имени; если после отсева пусто - остаётся всё.
- [ ] Тест `what_is_not_a_list_of_models_is_not_taken_for_one`: `{}`, `{"error":..}`, строка, `{"data":"x"}` -> `None`; пустой список - `Some(пусто)`; повтор имени один раз; имя с управляющим знаком пропущено, остальные целы; не больше 2000.
- [ ] Код, тесты зелёные.

### Задача 4: Отказы

**Файлы:** создать `refusal.rs`; изменить `failure.rs`.

**Интерфейс:** `Failure` получает `said: Option<String>` (слова сервиса) и `pictures: bool`; `Display` пишет только `text`, `String::from(Failure)` и `Failure::told()` - вместе со словами сервиса; `Failure::no_pictures()`. `refusal::read(status: u16, body: &[u8], key: &str, question: bool) -> Failure`.

- [ ] Тест `each_answer_of_a_service_becomes_its_own_refusal`: вся таблица ошибок замысла, для проверки и для вопроса; слова о длине из пятнадцати сервисов; `insufficient_quota` при 429 - `Refused`; 403 при вопросе - `Refused`, при проверке - `Unsuitable`; 3xx - "сервис переехал".
- [ ] Тест `the_words_of_a_service_never_carry_the_key`: ключ и его куски от 8 знаков вырезаны, одна строка до 200 знаков, HTML не показывается, у 401 слов нет вовсе; в `Display` слов сервиса нет.
- [ ] Код, тесты зелёные.

### Задача 5: Сеть и клиент

**Файлы:** создать `net.rs`, `gigachat.rs`, `fake_api.rs`; дописать `api.rs`; в `system_network.rs` функция `proxied(builder) -> builder`: посредник Windows читается на каждый запрос, если нет переменных `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`. Сертификаты - `src-tauri/certs/`.

**Интерфейс:**
- `pub struct Connection { id: u32, service: String, name: String, format: Format, address: String, extra: String, model: Option<String>, translation_model: Option<String>, own_models: Vec<String>, window: Option<usize>, scope: Option<String> }` (camelCase в JSON); `Connection::alone()`, `about() -> String` ("DeepSeek, OpenAI Chat Completions, api.deepseek.com"), `near()`.
- `#[derive(Clone)] pub struct Api`; `Api::new(net: Net, connection: Connection, key: Result<String, String>)`, `catalog()`, `select(model)`, `refresh(by_hand, cancel, closed) -> Result<Catalog, Failure>`, `ask(Question { model, instructions, prompt, images, delta }, cancel, closed) -> Result<Answer, Failure>`, `prove(model, ..) -> Result<(), Failure>`.
- `api::look_up(net, draft: &Connection, detect: bool, key, cancel, closed) -> Result<Found, Failure>`, `Found { format: Option<Format>, address: String, models: Vec<ModelOption>, scope: Option<String> }`.

- [ ] Тест `a_question_goes_with_its_key_to_its_address_only`: заголовки каждого формата (`Authorization: Bearer`, `x-api-key`, `x-goog-api-key`, `api-key` у Azure, `Api-Key` и `x-project` у Yandex), перенаправление не выполняется, второй сервер ничего не получил.
- [ ] Тест `a_request_to_think_less_is_dropped_for_a_model_that_refuses_it`: 400 на первое поле, 422 на второе, третий запрос без них проходит; следующий вопрос той же модели сразу без них; отказ "слишком длинный" полей не убирает; если отказ на всё - показан первый, а запомнено ничего.
- [ ] Тест `silence_ends_a_request_and_a_slow_answer_does_not`: пределы передаются в тест короткими; отмена обрывает за 100 мс; после `finish_reason` счёт ждут не дольше 2 с.
- [ ] Тесты `a_service_that_answers_at_once_is_read_too`, `a_page_in_place_of_an_api_is_named`: `Content-Type: application/json` при `stream:true`; HTML с кодом 200 в списке и в ответе.
- [ ] Тест `a_check_spends_nothing`: только `GET`; нет списка (404, 405) - годится; 401 на вопросе, список открыт - фоновая проверка ничего не лечит, ручная задаёт один вопрос.
- [ ] Тест `the_window_comes_from_the_person_then_the_list_then_the_table`; у Ollama: число человека, `num_ctx` модели, 16384, не больше `context_length`; у облака Ollama `num_ctx` не шлётся; у llama.cpp - `/props`.
- [ ] Тест `the_format_of_an_address_is_found_by_its_list`: пять видов серверов, адрес без `/v1`, все 401 -> ключ не принят, ничего знакомого -> `format: None`, никто не слушает -> `Unavailable`.
- [ ] Тест `gigachat_gets_its_pass_and_keeps_it`: `Basic`, `RqUID`, `scope`; код 7 -> следующий вид доступа; один пропуск на два вопроса; за минуту до конца и после 401 новый; `expires_at` в секундах и в миллисекундах; ключ не уходит на адрес вопросов.
- [ ] Живой запрос без ключа (вручную, `#[ignore]`): `ngw.devices.sberbank.ru:9443` и `api.giga.chat` отвечают отказом в ключе, а не ошибкой сертификата; обычный клиент к ним не проходит.
- [ ] Код, тесты зелёные.

### Задача 6: Хранение

**Файлы:** создать `store.rs`; в `secret_file.rs` слова об ошибках отдать вызывающему.

**Интерфейс:** `Store::new(config_dir: &Path)`, `load() -> (Vec<Connection>, Option<String>)`, `save(&[Connection]) -> Result<(), String>`, `key(id) -> Result<Option<String>, String>`, `keep_key(id, &str)`, `forget_key(id)`, `next(&[Connection]) -> u32`.

- [ ] Тест `connections_outlive_a_restart_and_the_key_is_in_neither_file`: ключа нет в `connections.json`; в Windows его нет и в файле ключа, в Linux права `0600`.
- [ ] Тест `a_damaged_list_is_set_aside`: файл переименован в `connections.damaged.json`, приложение запускается; одна непонятная запись не теряет остальные; номер не занимает место оставшегося файла ключа.
- [ ] Тест `a_key_that_cannot_be_read_does_not_drop_the_connection`.
- [ ] Код, тесты зелёные.

### Задача 7: Сервисов становится сколько угодно

**Файлы:** `providers.rs`, `connection.rs`, `core.rs`, `session.rs`, `compaction.rs`, `lib.rs`.

**Интерфейс:**
- `ProviderId::Api(u32)`, `Copy`, в JSON `api-3`; `ProviderId::code(self) -> String`, `ProviderId::parse(&str) -> Option<Self>`, `subscriptions() -> [ProviderId; 3]`.
- `Providers`: таблица клиентов; `put_api(connection, key)`, `drop_api(id)`, `api_net() -> Net`; ветки в `refresh_models(provider, by_hand, cancel)`, `remember_model`, `select_model`, `answer`, `compress`, `translate`, `catalog_snapshot`, `settled_catalog`. `accepts_images(provider, model: Option<&UiModel>)`.
- `Settings.connections: Vec<Connection>`, `Settings::connection(provider)`, `connection_mut(provider)`, `title_of(provider) -> String`, `services() -> Vec<ProviderId>`; `to_file` их не пишет; `at_start(saved, workspace, registered, connections)`.
- `ProviderStates::of(provider)`, `of_mut(provider)`; наружу ключи `api-3` рядом с тремя подписками.
- `Links::of`, `Links::forget`; `Turns::add(provider, alone)`, `remove(provider)`, `alone(provider) -> bool`; `Job.alone: bool`; `next_compaction(provider, alone, budget)`.
- `Link::phase`: `Api` без ключа - `SignedOut`; `Link::wait(name: &str, ..)`.

- [ ] Тест `a_provider_is_written_as_the_window_knows_it`: `chatgpt`, `api-3`; `api-0`, `api-`, `api-03`, `API-3`, `api-99999999999` - не сервис.
- [ ] Тест `the_window_gets_a_card_for_each_connection` и `the_settings_file_knows_nothing_of_connections`; прежняя версия читает новый файл с `api-3` как "только расшифровка".
- [ ] Тест `a_service_of_ones_own_computer_takes_one_request_at_a_time`: сжатие уступает ответу, перевод идёт раньше сжатия; у DeepSeek - одновременно. По образцу тестов Antigravity.
- [ ] Тест `what_comes_for_a_removed_connection_changes_nothing`: конец проверки, перевода, сжатия и счёт длины после `drop_api`.
- [ ] Прежние тесты зелёные без изменения смысла.

### Задача 8: Команды окна

**Файлы:** создать `src-tauri/src/api_connections.rs`; `lib.rs` (список команд, запуск).

**Интерфейс:** черновик `Draft { id: Option<u32>, service, name, key, extra, address, format: Option<Format>, window: Option<usize> }`; ошибка `{ field: "key" | "address" | "extra" | "format" | "model" | null, text }`.
- `api_services() -> Vec<ServiceView>`; `look_up_api(draft) -> Found`; `connect_api(draft, model)`; `change_api(draft, model)`; `disconnect_api(provider)`; `cancel_api_check()`; `open_api_page(service)`.

- [ ] Тест `a_connection_is_kept_only_after_the_model_has_answered`: отказ, отмена и закрытие формы ничего не пишут; удача пишет ключ, список, карточку; имя второго - "DeepSeek 2"; выбранный сервис прежний, а при "Никто" - новый.
- [ ] Тест `a_change_of_words_alone_asks_nothing`: новое название и память - без запросов; новая модель, ключ, адрес - один вопрос; новый сервер без ключа - отказ у поля "Ключ"; прежний ключ туда не ушёл.
- [ ] Тест `a_disconnected_service_leaves_no_key`: ключ стёрт, строка исчезла, отвечает "Никто"; во время ответа - отказ; во время расшифровки можно.
- [ ] Тест `a_key_shows_nowhere`: после подключения, отказа и сбоя ключа нет в журнале, в `settings.json`, `connections.json`, в снимке состояния окна и в тексте ошибок.
- [ ] Запуск: подключения читаются раньше настроек, номера живут без повторов, проверки идут и для них.

### Задача 9: Снимки, которых модель не приняла

**Файлы:** `lib.rs` (`begin_generation`, `screenshots_for`, `left_out`), `api.rs`.

- [ ] Тест `an_answer_goes_again_without_pictures_the_model_refused`: первый запрос со снимком - 400 о картинке, второй без него - ответ; под ответом "Снимки экрана модель не увидела: она их не принимает"; следующий ответ сразу без снимков; если второй тоже отказ - показан он, а модель не помечена.
- [ ] Тест: `pictures: Some(false)` из списка - снимки не читаются с диска вовсе; у GigaChat всегда так.
- [ ] Код, тесты зелёные.

### Задача 10: Строки в окне "Модели" и быстрый список

**Файлы:** `types.ts`, `provider-connection.ts`, `model-choice.ts`, `room-helpers.ts`, `command-pending.ts`, `service-row.tsx`, `service-state.tsx`, `models-dialog.tsx`, `model-list.tsx`, `testing/entry.tsx`, `styles.css` и их тесты.

**Интерфейс:** ``type ProviderId = 'chatgpt' | 'antigravity' | 'claude' | `api-${number}` ``; `ApiConnection` в `Settings.connections`; `serviceIds(settings)`, `serviceName(settings, id)`, `isApi(id)`, `connectionOf(settings, id)` вместо `providerIds` и `providerNames`; `MANY_MODELS = 20`; строка списка `{ kind: 'more', key, id, count, disabled: true }`.

- [ ] Тесты Node: порядок (подписки, затем подключения), слова "Ключ не принят" и "Не подходит", сохранённая модель и модель перевода из подключения, строка "Ещё 411 моделей: начни вводить название" без поиска и её отсутствие с поиском, выбранная модель видна.
- [ ] Тесты браузера: строка по API, под стрелкой - перевод, строка о подключении, "Проверить сейчас", "Изменить", "Ключи и расходы", "Отключить" с вопросом; "Заменить ключ"; клавиатура проходит мимо строки "Ещё"; прежние тесты подписок целы.
- [ ] Код, тесты зелёные.

### Задача 11: Форма подключения

**Файлы:** создать `src/api-connections.ts`, `src/api-connections.test.mjs`, `src/api-connection-dialog.tsx`, `tools/browser-check/api-connections.spec.mjs`; `app.tsx`, `styles.css`.

- [ ] Тесты Node: слова о плате (платный, свой компьютер, чужой адрес без цены), куда уйдёт разговор, какие поля нужны, что считается изменением, поиск по моделям с именем не из списка.
- [ ] Тесты браузера: путь DeepSeek от кнопки до строки; ошибка у поля ключа, введённое цело; "Отмена" во время проверки; закрытие отменяет; Ollama без ключа; Yandex с каталогом; свой адрес с неизвестным форматом просит формат; "Изменить" не показывает ключ; Escape, Enter и порядок Tab; ширина 360; тёмное и светлое оформление.
- [ ] Код, тесты зелёные.

### Задача 12: Всё вместе

- [ ] README: раздел о подключении по API, что платно, где лежит ключ, форматы и сервисы.
- [ ] Все проверки из общих требований, `cargo clippy`, `marks.mjs`; Linux - `linux-worktree-check.sh` (старый журнал перед запуском удалить).
- [ ] Собранное приложение с подставными серверами четырёх форматов на этом компьютере: подключить, спросить, перевести, подвести итог, сменить модель, отключить, перезапустить; журнал и файлы без ключа.
- [ ] Свежий проверяющий по навыку superpowers:requesting-code-review; найденное исправить, проверки повторить.
- [ ] Замысел: отметить, что сделано, что не проверено без ключа.
