# Подключения не слетают (этап 1) — план работ

> **Для исполнителя:** обязательный навык — superpowers:subagent-driven-development или superpowers:executing-plans. Шаги отмечаются флажками (`- [ ]`).

**Цель:** вход, выбранная модель и галочки переживают обрыв сети, долгий ответ, отмену запроса, сон и перезапуск; после сбоя сервис возвращается сам; ChatGPT может подключить любой человек.

**Устройство:** Клиенты в `providers/` возвращают вид сбоя (`Failure`), а не строку, и вход стирает только вид «вход отклонён». Решения «что с сервисом, когда проверить снова, ждёт ли перевод» живут в новом модуле `connection.rs` без сети и без Tauri; `lib.rs` запускает проверки и запросы. Вход ChatGPT лежит в одном общем хранилище (`LoginStore`): зашифрованный файл, одно продление на всех, отмена ответа его не обрывает.

**Технологии:** Rust (Tauri 2, tokio, reqwest, serde, windows 0.62), TypeScript и React, node:test, Playwright.

**Замысел:** `docs/superpowers/specs/2026-12-22-model-connections-design.md`, раздел «Этап 1» и всё до него. Исполнитель читает его вместе с планом. Раздел «Чего нельзя допустить» — часть требований к каждой задаче. Этап 2 (быстрый список, окно «Модели», «Никто») сюда не входит.

## Общие требования

- В плане нет шагов коммита. Исполнитель не запускает `git commit` и `git push`: коммит делается только по отдельной просьбе пользователя.
- Работа идёт в основной папке проекта на ветке `main`. В той же папке может работать другая сессия. Менять только файлы, названные в задачах. Перед каждым прогоном тестов смотреть `git status`: чужие правки не трогать и не откатывать.
- Номер версии не меняется. Выпуска нет.
- Задачи идут по порядку. Если пробы задачи 1 ждут пользователя, можно делать задачи 2–8: от проб там зависит только вход в Antigravity (задача 5). До пробы его делают по пути Б, после удачной пробы заменяют на путь А.
- Все прежние тесты проходят. Меняются только те, что названы в задачах, и места, где тест сравнивал ошибку-строку: теперь он сравнивает `failure.text` или `failure.kind`.
- `providers.rs` и `providers/` не зависят от остального приложения, журнала тоже: их проверяет отдельная сборка `conn-check`.
- Порядок замков в `lib.rs`: `session`, потом `view`, потом `links`. Под замком `links` других замков не берут.
- Числа из замысла:
  - повторы после «не отвечает»: 5 с, 15 с, 1 минута, потом каждые 5 минут; список моделей стареет за час;
  - Claude: проверка входа 5 с и один повтор 10 с, запрос 120 с, вход 300 с;
  - ChatGPT: продлить на проверке, если осталось меньше 5 минут; перед запросом — меньше 95 с; служебный запрос и ожидание при закрытии до 30 с; вход 1200 с; ответ 90 с;
  - Antigravity: вход до 5 минут, запасной опрос каждые 5 с.
- Каждый запрос к настоящей модели тратит лимит подписки: только с согласия пользователя. В аккаунты входит сам пользователь.
- Ключи, код входа, почта, номер аккаунта и адрес страницы входа не попадают в журнал, тексты ошибок, вывод сценариев и git. Репозиторий открыт всем: имён людей и путей вида `C:\Users\<имя>` в нём нет.
- К человеку не обращаемся в мужском или женском роде. Тексты для него — по-русски, комментарии в коде — по-английски.
- Команды проверки, PowerShell, из корня проекта:
  - Rust: `cd src-tauri; & "$env:USERPROFILE\.cargo\bin\cargo.exe" test --lib --quiet` → `test result: ok`, ни одного `FAILED`. Один модуль: `... test --lib connection:: --quiet`. В Bash сначала `export PATH="$HOME/.cargo/bin:$PATH"`.
  - Подключения с программой-подменой на Windows: `powershell -File artifacts\real-app-check\conn-check\run.ps1` → `test result: ok` (сценарий создаёт задача 3).
  - Linux, туда входят тесты с подменой на `sh`: `wsl.exe -d Ubuntu-22.04 -- bash /mnt/d/projects/voice-assistant-rust/artifacts/real-app-check/linux-check-parallel.sh` через инструмент PowerShell, в фоне → тесты Rust и Python проходят.
  - Node: `node --test (Get-ChildItem src\*.test.mjs).FullName` → `fail 0`. Типы: `npx tsc --noEmit -p .` → пустой вывод.
  - Браузер: в одном окне `npm run dev -- --port 1421 --strictPort`, в другом `cd tools/browser-check; npx playwright test` → все `passed`.

## Уточнения к замыслу

Решения этого плана, которых в замысле нет или которые его уточняют:

1. В замысле названа версия 0.9.0, сейчас вышла 0.10.0. Код подключений в ней тот же, основа замысла не изменилась.
2. Кнопка «Проверить вход» становится «Проверить сейчас» уже на этапе 1: так она названа в новых состояниях. Слово «Подключения» остаётся до этапа 2.
3. Claude Code без кода ошибки, но со словами `could not be refreshed` — это «вход отклонён». Такое приложение видело 5 декабря. 22 декабря проверено: без сети при просроченном входе Claude Code пишет другое (`Connection refused`), поэтому обрыв за потерю входа не примем.
4. «Сервис не подходит», найденное самим запросом, проверка в фоне не снимает, как и отклонённый вход. Иначе запросы пошли бы по кругу.
5. «Отказ», на который наткнулась сама проверка, показываем как «не подходит».
6. На карточке значок говорит «Не подходит», причина стоит строкой ниже: в значок фраза не помещается.
7. Доступ ChatGPT, который кончается раньше, чем разрешено продление, работает до своего конца. Кончился — «не отвечает».

## На что смотреть при проверке

Случаи, которые замысел подразумевает, но в его списке проверок их нет. Тест на каждый стоит в задаче, которой принадлежит код.

1. **OpenAI продлила вход и не прислала новый ключ продления.** Прежний ключ остаётся. И наоборот: новый ключ пришёл, а остальной ответ непонятен — ключ сохраняем, иначе вход пропадёт (задача 9).
2. **Часы компьютера перевели назад.** Вход не блокируется до «настоящего» времени: приложение продлевает его сразу (задача 9).
3. **Комнату сменили, пока перевод ждал сервис.** Фразы прежней комнаты сами не переводятся, ожидание сервиса остаётся (задача 8).
4. **Путь к программе сменили, пока сервис «не отвечает».** Паузы и причина забыты, проверка идёт сразу (задача 6).
5. **Диск не принимает файл входа.** Вход работает из памяти, человек об этом знает, запись повторяется сама (задача 9).

## Файлы

| Файл | За что отвечает |
|---|---|
| `src-tauri/src/providers/failure.rs` (новый) | вид сбоя и текст для человека |
| `src-tauri/src/connection.rs` (новый) | состояние сервиса, паузы, что снимает сбой, ждёт ли перевод. Только решения |
| `src-tauri/src/providers/secret_file.rs` (новый) | один зашифрованный файл на диске |
| `src-tauri/src/providers/chatgpt_login.rs` (новый) | запись входа ChatGPT, продление, выход, таблица отказов OpenAI |
| `src-tauri/src/providers/fake_openai.rs` (новый, только для тестов) | сервер-подмена вместо OpenAI |
| `src-tauri/src/providers.rs`, `providers/{claude,chatgpt,antigravity}.rs` | клиенты |
| `src-tauri/src/lib.rs` | запуск проверок и запросов, команды окна |
| `src-tauri/src/{translation,compaction,session,context,core,journal}.rs` | перевод и сжатие ждут сервис, поля карточки, журнал |
| `src/provider-connection.ts`, `ui-state.ts`, `connection-card.tsx`, `room-language-bar.tsx`, `types.ts` и их тесты | надписи, правила, кнопки |
| `artifacts/real-app-check/conn-check/` (в git его нет) | пробы и проверка с программой-подменой |

---

### Task 1: Три пробы на чужих сервисах (вместе с пользователем, до основной работы)

**Файлы:**
- Создать, вне git: `artifacts/real-app-check/conn-check/chatgpt-login-probe.mjs`, `artifacts/real-app-check/conn-check/probe-results.md`

**Связи:**
- Берёт: ничего.
- Даёт: задаче 5 — путь входа А или Б; задаче 9 — вид `earliest_refresh_at` и ошибок продления; задаче 11 — работает ли регистрация с нуля.

- [ ] **Шаг 1: Написать сценарий пробы ChatGPT.** Без параметров сценарий берёт `registration.json` и `host-id.json` из `%APPDATA%\local.sobesednik.desktop\chatgpt`, только читает. С параметром `--dynamic`: `client_id=dynamic_agent_client`, `agent_name_hint=While We Talk`, свой номер установки, всё во временной папке. Адрес, права, PKCE и приём ответа — как в `ChatGpt::connect`. Браузер сценарий открывает сам. После входа: обмен кода, одно продление (`grant_type=refresh_token`, выданный `client_id`, `refresh_token`, `resource=https://api.openai.com/v1`, без `scope`), отмена ключа на `/api/accounts/oauth/revoke`, ещё одно продление уже отменённым ключом.
  Печатает только: имена и типы полей; `refresh_token: есть/нет`; `expires_in`; права; вид `earliest_refresh_at` и сдвиг от «сейчас» в секундах; сменился ли ключ после продления; первые 6 знаков и длину `client_id`, пришёл ли он вместе с кодом; для последнего продления — код HTTP, код ошибки и где он лежит (`error` строкой или `error.code`). Ключи, код входа, почту, `sub` и адрес не печатает.
- [ ] **Шаг 2: Проверить, что сценарий молчит о секретах.** `node chatgpt-login-probe.mjs --self-check` разбирает выдуманный ответ, где каждое значение содержит слово `SECRET`. Ожидаемо: разбор напечатан, слова `SECRET` в выводе нет.
- [ ] **Шаг 3: Спросить пользователя и провести обе пробы.** Сказать заранее: сценарий только откроет страницу, войти нужно самостоятельно; в настройках ChatGPT появится приложение «While We Talk», его можно удалить; если в While We Talk сейчас выполнен вход в ChatGPT, его, возможно, придётся повторить. К моделям сценарий не обращается, лимит не тратится.
- [ ] **Шаг 4: Проба Antigravity.** `agy login --help`, затем с согласия пользователя `agy login` без окна терминала (`CREATE_NO_WINDOW`, пустой ввод). Записать: открылся ли браузер, код выхода, сколько ждал, что говорит `agy login --status` после.
- [ ] **Шаг 5: Записать итоги в `probe-results.md` и применить таблицу.**

| Что увидели | Что делаем |
|---|---|
| Ключа продления нет | Стоп. Обрыв через час так не вылечить, вернуться к пользователю |
| `earliest_refresh_at` — число секунд, строка со временем или его нет | Задача 9 разбирает все три вида. Другой вид — добавить его туда |
| Регистрация с нуля не прошла | В задаче 11 вместо неё ошибка «OpenAI не зарегистрировала приложение. Подключить ChatGPT на этом компьютере пока нельзя». Остальное без изменений |
| `agy login` без терминала работает / не работает | В задаче 5 путь А / путь Б |

---

### Task 2: Вид сбоя вместо строки

**Файлы:**
- Создать: `src-tauri/src/providers/failure.rs`
- Изменить: `src-tauri/src/providers.rs`, `providers/{claude,chatgpt,antigravity}.rs`, `context.rs`, `translation.rs`, `compaction.rs`, `session.rs`, `lib.rs`

**Связи:**
- Берёт: ничего.
- Даёт всем: `providers::{Failure, FailureKind}` и ошибки всех методов `Providers` в этом типе.

```rust
/// Why a request to a service failed. The rest of the app looks at the kind, never at the words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// The person or the app stopped the request.
    Cancelled,
    /// No network, no time, a broken server or an unknown reason. The login stays.
    Unavailable,
    /// The service itself turned the login down.
    SignedOut,
    /// This request was refused: a limit, paid use, a model that is gone, a program that broke our rules.
    Refused,
    /// The service cannot work with this account or program.
    Unsuitable,
    /// There is no program at the given path.
    Missing,
    /// Another account answered, so the request stopped before it was sent.
    AccountChanged,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure { pub kind: FailureKind, pub text: String, pub code: Option<String> }
impl Failure {
    pub fn cancelled() -> Self;          // «Запрос отменён»
    pub fn unavailable(text: impl Into<String>) -> Self;   // and signed_out, refused, unsuitable, missing
    pub fn account_changed() -> Self;    // «Аккаунт Claude изменился. Проверяю его, попробуй ещё раз»
    /// The code goes into the journal: only small letters, digits and `_`, at most 64. Anything else is dropped.
    pub fn with_code(self, code: impl AsRef<str>) -> Self;
}
impl std::fmt::Display for Failure {}    // the text
impl From<Failure> for String {}
/// NotFound: «{program} не найден. Проверь путь к программе в настройках» (Missing). Otherwise Unavailable.
pub(super) fn spawn_failure(error: &std::io::Error, program: &str) -> Failure;
```

`From<String>` и `From<&str>` намеренно нет: компилятор покажет каждое место, где вид надо выбрать.

| Место | Вид |
|---|---|
| `check_cancel`, `lock_unless_cancelled`, `ensure_open`, «Вход отменён» | `Cancelled` |
| `busy()`, `validate_prompt`, снимки для Antigravity, «Выбери модель…», модели нет в каталоге, «Подтверди…», слишком длинный ответ | `Refused` |
| `EXTRA_USAGE_ON`, `NOT_CONFIRMED`, `OVERAGE_ERROR` (код `overage`), `CREDITS_REQUIRED` (код `credits_required`), инструменты, MCP, дополнительная автоматизация, смена модели, чужой сеанс | `Refused` |
| `LOGIN_EXPIRED`, «Вход в ChatGPT истёк…» | `SignedOut` |
| ключ API, тариф, управляемые настройки, старая программа, нет права `chatgpt.tokens.use.direct` | `Unsuitable` |
| программа не запустилась | `spawn_failure` |
| всё остальное: обрыв, вышло время, неверный JSON, непонятный каталог, код выхода не 0 | `Unavailable` |

Разборщики `chatgpt_models`, `antigravity_models`, `model_catalog`, `parse_reply` и окна моделей остаются на `String`: вид ставит тот, кто их зовёт.

- [ ] **Шаг 1: Написать тесты.** В `failure.rs`:

```rust
#[test]
fn a_code_is_kept_only_when_it_is_safe_for_the_journal() {
    let code = |code: &str| Failure::refused("Отказ").with_code(code).code;
    assert_eq!(code("refresh_token_reused").as_deref(), Some("refresh_token_reused"));
    assert_eq!(code("403").as_deref(), Some("403"));
    for bad in ["", "person@example.invalid", "Bearer abc", "eyJhbGciOi.J9", &"a".repeat(65)] { assert_eq!(code(bad), None, "{bad}"); }
}
#[test]
fn a_missing_program_differs_from_one_that_did_not_start() {
    let failure = |kind| spawn_failure(&std::io::Error::from(kind), "Claude Code");
    let missing = failure(std::io::ErrorKind::NotFound);
    assert_eq!((missing.kind, missing.text.as_str()), (FailureKind::Missing, "Claude Code не найден. Проверь путь к программе в настройках"));
    assert_eq!(failure(std::io::ErrorKind::PermissionDenied).kind, FailureKind::Unavailable);
}
```

В `providers.rs`:

```rust
#[test]
fn a_stopped_request_is_cancelled_and_a_busy_service_refuses() {
    let (yes, no) = (AtomicBool::new(true), AtomicBool::new(false));
    assert_eq!(check_cancel(&yes, &no).unwrap_err().kind, FailureKind::Cancelled);
    assert_eq!(check_cancel(&no, &yes).unwrap_err().kind, FailureKind::Cancelled);
    assert_eq!(busy().kind, FailureKind::Refused);
}
```

- [ ] **Шаг 2: Запустить.** `... test --lib failure:: --quiet` → не собирается: модуля `failure` нет.
- [ ] **Шаг 3: Перевести клиентов и `Providers` на `Failure` по таблице.** `after_refusal(&mut self, failure: &Failure)` у Claude смотрит на `kind == SignedOut` и `code == Some("overage")`, а не на слова.
- [ ] **Шаг 4: Перевести остальных.**
  - `context::{prepare_with, compress_with}`: `generate` даёт `Result<String, Failure>`, `commit` — `Result<(), Failure>`, обе функции возвращают `Failure`. Собственные ошибки — `refused`, отмена — `cancelled`.
  - `translation::Outcome::Failed(Failure)`. `is_transient` удалить: вместо него `failure.kind == FailureKind::Unavailable`. Тест `transient_errors_are_the_network_and_timeouts` удалить, остальные ждут того же, что раньше.
  - `Compactor::finish(&Job, Result<(), Failure>)`, `RoomSession::{finish_compaction, save_compaction}`, `compress_job` — так же. Сжатие, которому не дали сохранить часть, — `Failure::cancelled()`.
  - `sync_saved_room<T, E>(&self, &RoomSession, Result<T, E>) -> Result<T, E>`.
  - `begin_generation`: отменён ли запрос, решает `kind == Cancelled`, а не сравнение с «Запрос отменён». Ошибки сохранения — `refused`.
  - Команды Tauri по-прежнему отдают окну строку.
- [ ] **Шаг 5: Проверить.** Все тесты Rust → `ok`. `Grep` по `src-tauri/src`: сравнений `== "Запрос отменён"` и `is_transient` нет.

---

### Task 3: Claude — настоящая причина отказа и вход, который не стирается

**Файлы:**
- Изменить: `src-tauri/src/providers/claude.rs`, `src-tauri/src/providers.rs`, `src-tauri/src/lib.rs` (вызовы `refresh_models`)
- Создать, вне git: `artifacts/real-app-check/conn-check/run.ps1`; изменить там `fake-claude.rs`, `conn-check-tests.rs`

**Связи:**
- Берёт: `Failure` (задача 2).
- Даёт: `Providers::watch(&self, sink: EventSink)`; `ProviderEvent::Retrying { provider: ProviderId, reason: String }`; `Providers::refresh_models(&self, provider, cancel: Arc<AtomicBool>) -> Result<Catalog, Failure>`; `Providers::login_claude(&self, cancel) -> Result<(), Failure>` — только вход, каталог загружает проверка после него; `Events` для остальных клиентов.

```rust
/// Where the clients report what happens before a request ends. Set once; copies and new clients share it.
#[derive(Clone, Default)]
struct Events(Arc<std::sync::OnceLock<EventSink>>);
impl Events { fn set(&self, sink: EventSink); fn send(&self, event: ProviderEvent); }

/// How long `auth status` may take: the first try and its only repeat. A field of `Claude`, so the tests shorten it.
const LOGIN_WAITS: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(10)];
/// What the last message of a failed reply means. `error` and `text` come from the message, `status` is `api_error_status`.
fn reply_failure(error: Option<&str>, status: Option<u64>, text: &str) -> Failure;
/// Why Claude Code repeats a request, or None when the repeat is not about the network or the server.
fn retry_reason(status: Option<u64>) -> Option<&'static str>;
```

- [ ] **Шаг 1: Написать общие тесты в `claude.rs`.** `test_folder(name)` — новая пустая папка во временной, у каждого теста своя. Ею пользуются и следующие задачи.

```rust
#[test]
fn each_refusal_of_claude_has_its_own_kind() {
    use FailureKind::*;
    let auth = Some("authentication_failed");
    for (error, status, text, kind) in [
        (auth, Some(401), "Failed to authenticate. API Error: 401 Invalid bearer token", SignedOut),
        (auth, Some(403), "Your account does not have access to Claude. Please login again or contact your administrator.", SignedOut),
        (auth, None, "Failed to authenticate: OAuth session expired and could not be refreshed", SignedOut),
        (auth, Some(403), "Failed to authenticate. API Error: 403 Request not allowed", Unavailable),
        (auth, None, "Failed to authenticate", Unavailable),
        (Some("server_error"), None, "API Error: Connection dropped (ECONNRESET)", Unavailable),
        (Some("server_error"), Some(500), "API Error: 500", Unavailable),
        (Some("server_error"), Some(529), "API Error: 529 Overloaded", Unavailable),
        (Some("rate_limit"), Some(429), "You've hit your limit · resets 5pm", Refused),
        (Some("model_not_found"), Some(404), "model: claude-sonnet-x", Refused),
        (Some("invalid_request"), Some(400), "API Error: 400", Refused),
        (None, None, "", Unavailable),
    ] {
        let failure = reply_failure(error, status, text);
        assert_eq!((failure.kind, failure.code), (kind, status.map(|status| status.to_string())), "{status:?} {text}");
        assert!(!failure.text.contains("API Error"), "человек видит наш текст: {}", failure.text);
    }
}
#[test]
fn only_a_lost_network_or_a_broken_server_is_reported_while_claude_repeats() {
    assert_eq!(retry_reason(None), Some("Нет связи с Claude"));
    assert_eq!(retry_reason(Some(529)), Some("Сервер Claude перегружен"));
    assert_eq!(retry_reason(Some(503)), Some("Ошибка на сервере Claude"));
    for status in [401, 403, 429] { assert_eq!(retry_reason(Some(status)), None); }
}
#[tokio::test]
async fn a_missing_program_and_an_api_key_keep_the_login() {
    let never = AtomicBool::new(false);
    let mut cli = Claude::new(PathBuf::from("no-such-claude-program"), test_folder("missing").join("work"));
    cli.bind_identity(Some("account".into()));
    assert_eq!(cli.refresh(&never, &never).await.unwrap_err().kind, FailureKind::Missing);
    assert!(cli.catalog.connected);
    assert_eq!(parse_auth(&auth("api_key", "firstParty", "pro", "a@example.invalid")).unwrap_err().kind, FailureKind::Unsuitable);
}
```

  И один в `providers.rs`; `Providers::new` получает несуществующие программы:

```rust
#[tokio::test]
async fn a_check_waits_for_a_client_taken_for_a_moment() {
    let folder = std::env::temp_dir().join(format!("check-waits-{:032x}", rand::random::<u128>()));
    let providers = Providers::new(folder.clone(), "no-such-agy".into(), folder.join("work"), "no-such-claude".into()).unwrap();
    let taken = providers.claude.lock().await;
    let check = providers.refresh_models(ProviderId::Claude, Arc::new(AtomicBool::new(false)));
    tokio::pin!(check);
    assert!(tokio::time::timeout(Duration::from_millis(100), &mut check).await.is_err(), "ждёт, а не отвечает «занято»");
    drop(taken);
    assert_eq!(check.await.unwrap_err().kind, FailureKind::Missing);
}
```

- [ ] **Шаг 2: Написать тесты с программой-подменой (`#[cfg(unix)]`).** Помощник `fake_claude(name: &str, status: &str, print: &str) -> (PathBuf, Claude)` пишет сценарий `sh` по образцу соседних тестов: `status` и `print` — строки оболочки для `auth status` и `--print`, каждый вызов дописывает слово `status` или `print` в `calls.txt`, папка сценария лежит в `$here`. Клиент он отдаёт готовым: вход `AUTH`, четыре стандартные модели, выбрана `sonnet`, доплата подтверждена, `login_waits = [1 с, 1,5 с]`. `untouched(&Claude) -> bool` проверяет, что всё это на месте. `GOOD` — строки оболочки, которые печатают удачный ответ «Готово»: `cat <<'EOF'` с `init` и `result`, как в соседних тестах.

```rust
#[cfg(unix)] #[tokio::test]
async fn a_slow_or_cancelled_check_keeps_the_login() {
    let (folder, mut cli) = fake_claude("slow", "exec sleep 6", "true");
    let never = AtomicBool::new(false);
    let failure = cli.answer("Вопрос", &[], no_delta(), &never, &never, true).await.unwrap_err();
    assert_eq!(failure.kind, FailureKind::Unavailable);
    assert!(untouched(&cli));
    assert_eq!(std::fs::read_to_string(folder.join("calls.txt")).unwrap(), "status\nstatus\n", "один повтор проверки, запроса нет");
    let stop = Arc::new(AtomicBool::new(false));
    tokio::spawn({ let stop = stop.clone(); async move { tokio::time::sleep(Duration::from_millis(300)).await; stop.store(true, Ordering::Release); } });
    assert_eq!(cli.answer("Вопрос", &[], no_delta(), &stop, &never, true).await.unwrap_err().kind, FailureKind::Cancelled);
    assert!(untouched(&cli));
}
#[cfg(unix)] #[tokio::test]
async fn an_unclear_check_is_repeated_once_and_only_claude_itself_ends_the_login() {
    let never = AtomicBool::new(false);
    let once = format!("if [ \"$(grep -c status \"$here/calls.txt\")\" = 1 ]; then echo '{{'; else echo '{AUTH}'; fi");
    let (_, mut cli) = fake_claude("once", &once, GOOD);
    assert_eq!(cli.answer("Вопрос", &[], no_delta(), &never, &never, true).await.unwrap().text, "Готово");
    let (_, mut cli) = fake_claude("out", r#"echo '{"loggedIn":false,"authMethod":"none"}'; exit 1"#, "true");
    assert_eq!(cli.refresh(&never, &never).await.unwrap_err().kind, FailureKind::SignedOut);
    assert!(!cli.catalog.connected && cli.catalog.models.is_empty());
}
```

  Ещё три теста с подменой:
  - `a_refusal_by_the_place_of_the_network_keeps_the_login`: `print` даёт `init`, два `system/api_retry` с `error_status: null`, `assistant` с `authentication_failed`, `result` с `is_error: true`, `api_error_status: 403`, текстом «…403 Request not allowed», код выхода 1. Ожидаемо: вид `Unavailable`, код `403`, `untouched`, приёмник `Events` получил ровно одно `Retrying` с «Нет связи с Claude».
  - `a_repeat_without_an_end_names_its_reason`: `api_retry` и потом `sleep 5`; предел запроса — поле `reply_wait` (120 с), в тесте 1 с. Ожидаемо: `Unavailable` с текстом «Нет связи с Claude», а не общим «не ответил вовремя».
  - `an_answer_refused_for_an_expired_login_names_it_and_disconnects` (есть): в `result` подделки добавить `"api_error_status":401`, ожидания прежние.

  Прежний общий тест `an_expired_login_is_named_instead_of_a_vague_failure`: `push` отказ теперь только запоминает, отдаёт его `finish()` — `SignedOut` с текстом `LOGIN_EXPIRED`.
- [ ] **Шаг 3: Запустить.** `... test --lib claude:: --quiet` → не собирается: нет `reply_failure`.
- [ ] **Шаг 4: Написать код.**
  - Тексты `reply_failure`: 401 и просьба войти (`login again`, `/login`, `could not be refreshed` в тексте при `authentication_failed`) — `LOGIN_EXPIRED`; другой 403 — «Claude не принимает запросы из этой сети»; `error` есть, а кода нет — «Нет связи с Claude»; нет ни того ни другого — «Claude Code не подтвердил завершение ответа. Попробуй ещё раз»; 529 и 5xx — как в `retry_reason`; 429 — «Достигнут лимит подписки Claude. Дождись обновления или выбери другую модель»; 404 — «Эта модель недоступна в подписке Claude. Выбери другую»; 400 и другие 4xx — «Claude отклонил запрос».
  - `Reply` больше не обрывает поток на `assistant` с `error`: запоминает `error` и текст и решает по `api_error_status` в `result`. Поток кончился без `result` — решает по запомненному. Событие `rate_limit_event` о доплате действует сразу, как раньше.
  - `auth_status` повторяется по `login_waits` только после `Unavailable`. Его ошибка нигде не зовёт `bind_identity(None)`. Ответ `loggedIn: false` — `bind_identity(None)` и `signed_out("Claude Code сообщил, что вход не выполнен")`.
  - `Claude::refresh(&mut self, cancel: &AtomicBool, closed: &AtomicBool) -> Result<Catalog, Failure>`. Неудачный или отменённый `login` ничего не стирает.
  - `Providers::refresh_models` ждёт клиента через `lock_unless_cancelled`: сжатие берёт его на мгновение, и ответ «занято» выглядел бы как отказ сервиса. `connect_provider` в `lib.rs` после удачного входа зовёт `refresh_models`; проверки по расписанию добавит задача 7.
- [ ] **Шаг 5: Собрать проверку для Windows.** `run.ps1`: складывает во временную папку `src/providers.rs`, `src/providers/` и `src/lib.rs` из двух строк (`#![allow(dead_code)]` и `pub mod providers;`), дописывает `conn-check-tests.rs` в конец `claude.rs`, собирает `fake-claude.rs` как `claude.exe`, ставит `FAKE_CLAUDE`, запускает `cargo test conn_check`. Программа-подмена читает рядом с собой `status.json`, `print.jsonl`, `print-code.txt`, `auth-delay.txt`, `answer-delay.txt`; файла нет — удачный ответ. Прежние три теста вместо печати проверяют: после отмены и долгой проверки вход, модели, выбор и галочка на месте, следующий ответ удался. Добавить туда случаи 403 и 401.
- [ ] **Шаг 6: Проверить.** Тесты Rust, `run.ps1`, Linux → `ok`.

---

### Task 4: Claude — каталог, доплата, смена аккаунта; сохранённая модель

**Файлы:**
- Изменить: `src-tauri/src/providers/claude.rs`, `providers.rs`, `providers/{chatgpt,antigravity}.rs`, `lib.rs` (`preferred`, `setup`, `select_model`)

**Связи:**
- Берёт: `Failure`, `refresh(cancel, closed)` (задача 3).
- Даёт: `Catalog.overage_seen: bool`; `Providers::remember_model(&self, provider: ProviderId, model: Option<String>)`; `update_catalog(catalog: &mut Catalog, models: Vec<ModelOption>, saved: Option<&str>, usual: &str)`; поле `saved: Option<String>` у каждого клиента, `configure_cli` переносит его в новый.

```rust
/// What is known about paid use of Claude for one account. Lies in `claude-confirmed.json` next to `claude-windows.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Paid { account: String, confirmed: bool, paid_request: bool }
/// The models of a check. None: Claude Code confirmed the login but gave no catalog.
fn take_models(&mut self, found: Option<(Vec<ModelOption>, HashMap<String, String>)>);
/// The catalog request. Unlike a request to a model it may go to the network for the limits of the account.
fn catalog_command(executable: &Path, work_dir: &Path) -> Command;
```

Правила доплаты. `word` — что Claude Code сказал о доплате: «выключена», «включена» или «не знаю». «Не знаю» после «выключена» слово не меняет. После «включена» меняет, как сейчас: окно снова даёт галочку, а запросы без неё не идут, потому что `confirmed` уже «нет».

| Что случилось | `confirmed` | `paid_request` |
|---|---|---|
| слово «выключена» | да | не меняется |
| слово «включена» | нет | не меняется |
| «не знаю», аккаунт тот же | не меняется | не меняется |
| запрос пошёл в доплату | нет | да |
| галочка (при слове «включена» — отказ `EXTRA_USAGE_ON`) | да | нет |
| другой аккаунт | нет | нет |

`extra_usage = On`, если `word` «включена» или `paid_request`. `overage_seen = paid_request`, если слово не «включена»: тогда окно показывает галочку. `budget_confirmed = confirmed`, если `extra_usage` не `On`. Файл пишется, только когда запись изменилась, через временный, как `save_windows`; испорченный файл — пустая запись.

- [ ] **Шаг 1: Написать тесты.** В `claude.rs`. `account(&folder, "first")` — `Claude::new` с рабочей папкой `folder/work` и `bind_identity(Some("first".into()))`, так что `claude-confirmed.json` ложится в `folder`:

```rust
#[test]
fn the_confirmation_outlives_the_app_for_the_same_account_only() {
    let folder = test_folder("confirmed");
    let mut cli = account(&folder, "first");
    cli.apply_extra_usage(ExtraUsage::Unknown);
    assert!(!cli.catalog.budget_confirmed);
    cli.confirm_subscription().unwrap();
    // The next run: Claude Code says nothing about paid use.
    let next = |name: &str| { let mut cli = account(&folder, name); cli.apply_extra_usage(ExtraUsage::Unknown); cli };
    assert!(next("first").catalog.budget_confirmed);
    account(&folder, "first").apply_extra_usage(ExtraUsage::On);
    assert!(!next("first").catalog.budget_confirmed, "слово «включена» отменяет подтверждение сразу");
    next("first").confirm_subscription().unwrap();
    assert!(next("first").catalog.budget_confirmed);
    assert!(!next("second").catalog.budget_confirmed, "другой аккаунт");
}
#[test]
fn paid_use_seen_by_a_request_is_lifted_only_by_the_checkbox() {
    let folder = test_folder("paid");
    let mut cli = account(&folder, "first");
    cli.apply_extra_usage(ExtraUsage::Off);
    cli.after_refusal(&Failure::refused(OVERAGE_ERROR).with_code("overage"));
    // Claude Code may answer from an old copy: its «off» does not lift the ban, after a restart either.
    for cli in [&mut cli, &mut account(&folder, "first")] {
        cli.apply_extra_usage(ExtraUsage::Off);
        assert_eq!((cli.catalog.extra_usage, cli.catalog.budget_confirmed, cli.catalog.overage_seen), (ExtraUsage::On, false, true));
        assert_eq!(cli.refusal(), Some(OVERAGE_SEEN));
    }
    cli.confirm_subscription().unwrap();
    assert_eq!((cli.catalog.extra_usage, cli.catalog.budget_confirmed, cli.catalog.overage_seen), (ExtraUsage::Off, true, false));
}
#[test]
fn without_a_catalog_the_models_of_the_account_stay() {
    let ids = |cli: &Claude| cli.catalog.models.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
    let mut cli = account(&test_folder("no-catalog"), "first");
    cli.saved = Some("claude-opus-5".into());
    cli.take_models(None);
    assert_eq!(ids(&cli), ["default", "sonnet", "opus", "haiku", "claude-opus-5"]);
    assert_eq!(cli.catalog.selected.as_deref(), Some("claude-opus-5"), "выбор не пропал");
    let model = |id: &str| ModelOption { id: id.into(), name: id.into(), context_window: None };
    cli.take_models(Some((vec![model("sonnet"), model("claude-opus-5")], Default::default())));
    cli.take_models(None);
    assert_eq!(ids(&cli), ["sonnet", "claude-opus-5"]);
}
#[test]
fn only_a_request_to_a_model_is_kept_off_the_network() {
    let quiet = |command: &Command| command.as_std().get_envs().any(|(key, value)| key == "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC" && value.is_some());
    let (program, work) = (Path::new("unused"), Path::new("unused-work"));
    assert!(quiet(&print_command(program, work, SYSTEM_PROMPT, true)));
    assert!(!quiet(&catalog_command(program, work)));
}
```

  С подменой (`#[cfg(unix)]`), `another_account_stops_the_request_before_it_is_sent`: у клиента отпечаток `previous`, `auth status` отвечает `AUTH`. Ожидаемо: `AccountChanged`; в `calls.txt` нет `print`; `connected`, модели пусты; следующий `refresh` удаётся.
  Прежние тесты `claude.rs`:
  - четыре берут рабочую папку `unused-work`: запись о доплате легла бы в `src-tauri`, одна на все тесты. Дать каждому свою `test_folder`: `account_change_or_lost_auth_invalidates_confirmation_and_old_catalog`, `what_claude_code_says_about_extra_usage_settles_the_confirmation`, `a_request_refused_for_missing_credits_is_not_paid_usage`, `after_a_refused_login_the_connection_asks_to_sign_in_again`. Ожидания прежние, кроме одного: в последнем `OVERAGE_ERROR` называет галочку «Доплата выключена», а не кнопку «Проверить вход»;
  - `a_compression_runs_beside_a_translation_and_its_refusal_reaches_the_next_request`: после доплаты перевод и сжатие отвечают `OVERAGE_SEEN`, а не `EXTRA_USAGE_ON`.

  В `providers.rs` переписать `removed_model_never_silently_falls_back`:

```rust
#[test]
fn a_saved_model_is_never_replaced_silently() {
    let mut catalog = Catalog::default();
    let mut selected = |ids: &[&str], saved: Option<&str>, usual: &str| {
        update_catalog(&mut catalog, ids.iter().map(|id| model(id)).collect(), saved, usual);
        catalog.selected.clone()
    };
    assert_eq!(selected(&["a", "b"], Some("b"), "a").as_deref(), Some("b"));
    assert_eq!(selected(&["a"], Some("b"), "a"), None, "пропала из каталога — не выбрана никакая");
    assert_eq!(selected(&["a", "b"], Some("b"), "a").as_deref(), Some("b"), "вернулась — выбрана снова");
    let mut fresh = Catalog::default();
    update_catalog(&mut fresh, vec![model("x"), model("a")], None, "a");
    assert_eq!(fresh.selected.as_deref(), Some("a"));
    update_catalog(&mut fresh, vec![model("x"), model("y")], None, "a");
    assert_eq!(fresh.selected.as_deref(), Some("x"), "модель никто не выбирал: обычная, а без неё первая");
}
```

- [ ] **Шаг 2: Запустить.** `... test --lib providers:: --quiet` → не собирается: нет `saved`, `take_models`, `catalog_command`.
- [ ] **Шаг 3: Написать код.**
  - `discover_models` запускает `catalog_command`. `Cancelled` и `Refused` она возвращает, любой другой сбой после подтверждённого входа — «каталога нет».
  - Другой аккаунт в `request`: `bind_identity(новый)` и `Failure::account_changed()`.
  - `detach`/`take_back`: `paid_request` копии переходит к клиенту при том же аккаунте. Запись клиента `take_back` кладёт на диск всегда: копия могла записать туда прежний аккаунт.
  - Тексты: `EXTRA_USAGE_ON` — «Включена доплата сверх подписки. Выключи Extra usage в настройках Claude и нажми «Проверить сейчас»». `OVERAGE_ERROR` — «Claude сообщил, что запрос пошёл в доплату сверх подписки. Запрос остановлен. Выключи Extra usage в настройках Claude и поставь галочку «Доплата выключена»». `OVERAGE_SEEN` — «Запрос к Claude уже уходил в доплату. Выключи Extra usage в настройках Claude и поставь галочку «Доплата выключена»». `NOT_CONFIRMED` — «Осталось проверить доплату. Открой «Подключения»».
  - `lib.rs`: в `setup` позвать `remember_model` для трёх сервисов из настроек; `preferred` удалить; `select_model` у клиента ставит и `saved`.
- [ ] **Шаг 4: Проверить.** Тесты Rust, `run.ps1`, Linux → `ok`. Тест `installed_cli_auth_and_catalog_smoke` (настоящий Claude Code, без трат) с `--ignored` → каталог получен, `extra_usage` больше не `Unknown`.

---

### Task 5: Antigravity — нет входа или нет связи

**Файлы:**
- Изменить: `src-tauri/src/providers/antigravity.rs`, `providers.rs`, `lib.rs` (`connect_provider`)

**Связи:**
- Берёт: `Failure`, `spawn_failure`, `update_catalog`; итог пробы 3 из задачи 1.
- Даёт: `Antigravity::refresh(&mut self, cancel: &AtomicBool, closed: &AtomicBool) -> Result<Catalog, Failure>`; `Providers::login_antigravity(&self, cancel: Arc<AtomicBool>) -> Result<(), Failure>`.

- [ ] **Шаг 1: Написать тесты.**

```rust
#[test]
fn the_exit_code_alone_does_not_say_that_there_is_no_login() {
    use FailureKind::*;
    for (code, output, kind) in [
        (Some(1), "", SignedOut),
        (Some(1), "not logged in", SignedOut),
        (Some(1), "could not verify saved credentials: invalid_grant", SignedOut),
        (Some(1), "could not verify saved credentials: dial tcp: no such host", Unavailable),
        (Some(0), "", Unavailable), (Some(2), "flag provided but not defined", Unavailable), (None, "", Unavailable),
    ] { assert_eq!(login_failure(code, output).kind, kind, "{code:?} {output}"); }
}
```

  В тест `CliResponse` добавить: `result` со `status: "ERROR"` и словом `quota` в причине — `Refused` «Достигнут лимит Antigravity»; без него — `Unavailable`.
  С подменой `agy` на `sh` (`#[cfg(unix)]`), `without_a_network_the_models_stay_and_without_a_login_they_go`: сначала `models` удаётся; потом `models` и `login --status` дают код 1 и `could not verify saved credentials` в stderr — `Unavailable`, модели и `connected` на месте; потом код 1 без этих слов — `SignedOut`, модели стёрты.
- [ ] **Шаг 2: Запустить.** `... test --lib antigravity:: --quiet` → не собирается: нет `login_failure`.
- [ ] **Шаг 3: Написать код.**
  - `fn login_failure(code: Option<i32>, output: &str) -> Failure`. `refresh` после неудачи `models` (кроме `Missing` и `Cancelled`) запускает `agy login --status` на 10 с и читает stdout и stderr вместе. Отмена останавливает программу.
  - Обычной модели больше нет: `update_catalog(.., saved, "")`, то есть первая из каталога.
  - **Путь А** (`agy login` работает без терминала): `login` запускает `agy login`, ждёт до 300 с, отмена его останавливает. Код не 0 — `Unavailable` «Вход в Antigravity не завершён. Попробуй ещё раз».
  - **Путь Б**: `lib.rs` открывает приложение Antigravity, как сейчас, а `login` раз в 5 с спрашивает `agy login --status`, до 300 с. Код 0 — вход есть.
  - Кнопка больше не ставит `auth_pending` без конца: вход Antigravity идёт через `begin_login`/`finish_login`, как у Claude.
- [ ] **Шаг 4: Проверить.** Тесты Rust, Linux → `ok`.

---

### Task 6: `connection.rs` — состояние сервиса, паузы, ожидание перевода

**Файлы:**
- Создать: `src-tauri/src/connection.rs`
- Изменить: `src-tauri/src/core.rs` (`ProviderState`: поля `phase: Phase`, `overage_seen: bool`), `lib.rs` (`mod connection`)

**Связи:**
- Берёт: `Failure`, `FailureKind`, `core::ProviderState`.
- Даёт задачам 7 и 8 всё ниже.

```rust
pub const PAUSES: [Duration; 4] = [Duration::from_secs(5), Duration::from_secs(15), Duration::from_secs(60), Duration::from_secs(300)];
pub const LIST_AGE: Duration = Duration::from_secs(3600);

/// The one state of a service that the window shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase { Working, Checking, Unavailable, Limits, ExtraUsage, Model, Auth, #[default] SignedOut, Missing, Unsuitable }
impl Phase { /** Working, Checking, Unavailable. */ pub fn can_answer(self) -> bool; }

/// Why translation waits for its service. Without `keep_queue` the queue becomes missed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wait { pub text: Option<String>, pub keep_queue: bool }
/// One check on its way. The end of an older one never closes a newer one.
#[derive(Clone)]
pub struct Check { pub cancel: Arc<AtomicBool>, serial: u64 }

#[derive(Default)]
pub struct Link { /* the trouble and who found it, the count of pauses, the check on its way, when to check next */ }
impl Link {
    pub fn check_started(&mut self, by_hand: bool) -> Check;
    pub fn cancel_check(&mut self);
    /// True: the result differs from the last one, so the journal writes it.
    pub fn check_done(&mut self, check: &Check, result: Result<(), &Failure>, now: Instant) -> bool;
    pub fn request_done(&mut self, result: Result<(), &Failure>, now: Instant);
    /// Claude Code repeats a request by itself: shown at once, not counted as a pause.
    pub fn retrying(&mut self, reason: &str, now: Instant);
    /// «Получить ответ», «Продолжить», «Перевести»: the pauses start anew, a silent service is checked at once.
    pub fn tried_by_hand(&mut self, now: Instant);
    pub fn window_opened(&mut self, provider: ProviderId, card: &ProviderState, now: Instant);
    pub fn check_now(&mut self, now: Instant);
    /// Another login or another program: everything known is forgotten. None: signed out, nothing to check.
    pub fn start_over(&mut self, check_at: Option<Instant>);
    pub fn due(&self) -> Option<Instant>;
    /// How many checks ended with a result.
    pub fn checks(&self) -> u64;
    pub fn phase(&self, provider: ProviderId, card: &ProviderState) -> Phase;
    pub fn reason(&self) -> Option<&str>;
    /// `own_model`: translation has a model of its own.
    pub fn wait(&self, provider: ProviderId, phase: Phase, own_model: bool) -> Option<Wait>;
}
#[derive(Default)]
pub struct Links { /* a Link for each service */ }
impl Links { pub fn of(&mut self, provider: ProviderId) -> &mut Link; }
/// «ChatGPT», «Antigravity», «Claude Code».
pub fn service_title(provider: ProviderId) -> &'static str;
```

Правила, которых подписи не задают:

- **Порядок состояний:** `auth_pending` → Auth; идёт проверка руками → Checking; сбой Missing, Unsuitable (и `Refused` от проверки), SignedOut → они; ChatGPT без входа → SignedOut; ни одна проверка ещё не закончилась → Checking; `extra_usage == On` → ExtraUsage; сбой Unavailable → Unavailable; лимит не подтверждён (кроме Antigravity) → Limits; выбранной модели нет в списке → Model; иначе Working.
- **Проверка в фоне** не снимает SignedOut и Unsuitable, найденные запросом, и свой `Unavailable` поверх них не пишет. Проверка руками снимает всё.
- **Пауза считается** при неудачной проверке и при первой неудаче запроса. Ещё один запрос, упавший, пока сбой уже посчитан, паузу не добавляет: это перевод и сжатие попали в один обрыв. Счёт начинают заново удачный запрос, `check_started(true)` и `tried_by_hand`.
- **`retrying`** показывает сбой сразу, паузу не считает и назначает проверку через 5 с. Без неё «не отвечает» осталось бы навсегда, если запрос остановят раньше, чем он закончится.
- **`Cancelled` и `Refused` от запроса** ничего не меняют. Отменённая проверка идёт снова сразу. `AccountChanged` — как `start_over(Some(now))`. Удачный запрос снимает любой сбой и повтор по паузе. Проверку, назначенную по другой причине, он не отменяет.
- **`window_opened`** назначает проверку, если состояние не Working и не Auth или список старше `LIST_AGE`. У ChatGPT без входа проверять нечего.

- [ ] **Шаг 1: Написать тесты.** `ready()` — карточка с входом, лимитом и выбранной моделью; `silent()` — `Failure::unavailable("Нет связи с Claude")`; `check(&mut link, by_hand, result, now) -> bool` — начало и конец проверки.

```rust
#[test]
fn without_a_network_the_pauses_grow_though_the_checks_pass() {
    let (now, mut link) = (Instant::now(), Link::default());
    check(&mut link, false, Ok(()), now);
    for pause in [5, 15, 60, 300, 300] {
        link.request_done(Err(&silent()), now);
        assert_eq!((link.phase(Claude, &ready()), link.due()), (Phase::Unavailable, Some(now + Duration::from_secs(pause))));
        check(&mut link, false, Ok(()), now);
        assert_eq!(link.phase(Claude, &ready()), Phase::Working);
    }
    link.request_done(Ok(()), now);
    link.request_done(Err(&silent()), now);
    assert_eq!(link.due(), Some(now + Duration::from_secs(5)), "удачный запрос начал счёт заново");
}
#[test]
fn a_silence_found_by_checks_is_forgotten_after_a_good_one() {
    let (now, mut link) = (Instant::now(), Link::default());
    for pause in [5, 15, 60] { check(&mut link, false, Err(silent()), now); assert_eq!(link.due(), Some(now + Duration::from_secs(pause))); }
    check(&mut link, false, Ok(()), now);
    assert_eq!(link.due(), None);
    check(&mut link, false, Err(silent()), now);
    assert_eq!(link.due(), Some(now + Duration::from_secs(5)));
    link.tried_by_hand(now);
    assert_eq!(link.due(), Some(now), "кнопка пробует сразу");
    for _ in 0..3 { check(&mut link, false, Err(silent()), now); }
    check(&mut link, true, Err(silent()), now);
    assert_eq!(link.due(), Some(now + Duration::from_secs(5)), "«Проверить сейчас» начинает счёт заново");
}
#[test]
fn requests_that_fail_together_take_one_pause() {
    let (now, mut link) = (Instant::now(), Link::default());
    check(&mut link, false, Ok(()), now);
    link.retrying("Нет связи с Claude", now);
    assert_eq!((link.phase(Claude, &ready()), link.due()), (Phase::Unavailable, Some(now + Duration::from_secs(5))), "видно сразу, до конца запроса");
    link.request_done(Err(&silent()), now);
    link.request_done(Err(&silent()), now + Duration::from_secs(1));
    assert_eq!(link.due(), Some(now + Duration::from_secs(5)));
}
#[test]
fn a_login_refused_by_a_request_is_not_lifted_in_the_background() {
    for failure in [Failure::signed_out("Вход истёк"), Failure::unsuitable("Не подходит")] {
        let (now, mut link) = (Instant::now(), Link::default());
        check(&mut link, false, Ok(()), now);
        link.request_done(Err(&failure), now);
        let refused = link.phase(Claude, &ready());
        check(&mut link, false, Ok(()), now);
        check(&mut link, false, Err(silent()), now);
        assert_eq!((link.phase(Claude, &ready()), link.due()), (refused, None));
        check(&mut link, true, Ok(()), now);
        assert_eq!(link.phase(Claude, &ready()), Phase::Working);
        // Found by a check, it goes with the next check.
        check(&mut link, false, Err(failure), now);
        check(&mut link, false, Ok(()), now);
        assert_eq!(link.phase(Claude, &ready()), Phase::Working);
    }
}
#[test]
fn each_state_of_the_card_has_its_phase() {
    let (now, mut link) = (Instant::now(), Link::default());
    assert_eq!(link.phase(Claude, &ProviderState::default()), Phase::Checking, "до первой проверки");
    assert_eq!(link.phase(Chatgpt, &ProviderState::default()), Phase::SignedOut, "входа нет, проверять нечего");
    check(&mut link, false, Ok(()), now);
    for (phase, card) in [
        (Phase::Working, ready()),
        (Phase::Auth, ProviderState { auth_pending: true, ..ready() }),
        (Phase::Limits, ProviderState { budget_confirmed: false, ..ready() }),
        (Phase::ExtraUsage, ProviderState { budget_confirmed: false, extra_usage: ExtraUsage::On, ..ready() }),
        (Phase::Model, ProviderState { selected_model: None, ..ready() }),
        (Phase::Model, ProviderState { selected_model: Some("removed".into()), ..ready() }),
    ] { assert_eq!(link.phase(Claude, &card), phase); }
    assert_eq!(link.phase(Antigravity, &ProviderState { budget_confirmed: false, ..ready() }), Phase::Working);
    for (failure, phase) in [(Failure::missing("Не найден"), Phase::Missing), (Failure::refused("Запрещено"), Phase::Unsuitable)] {
        check(&mut link, false, Err(failure), now);
        assert_eq!((link.phase(Claude, &ready()), link.due()), (phase, None), "повторов нет");
    }
    let by_hand = link.check_started(true);
    assert_eq!(link.phase(Claude, &ready()), Phase::Checking);
    link.check_done(&by_hand, Ok(()), now);
}
#[test]
fn a_cancelled_or_older_check_changes_nothing() {
    let (now, mut link) = (Instant::now(), Link::default());
    let first = link.check_started(false);
    link.cancel_check();
    assert!(first.cancel.load(Ordering::Acquire));
    let second = link.check_started(true);
    assert!(!link.check_done(&first, Err(&Failure::cancelled()), now));
    assert_eq!((link.phase(Claude, &ready()), link.checks()), (Phase::Checking, 0));
    assert!(link.check_done(&second, Ok(()), now), "первый результат");
    assert!(!check(&mut link, false, Ok(()), now), "второй удачный подряд в журнал не идёт");
    let third = link.check_started(false);
    link.check_done(&third, Err(&Failure::cancelled()), now);
    assert_eq!((link.phase(Claude, &ready()), link.due()), (Phase::Working, Some(now)));
}
#[test]
fn a_new_program_or_another_account_forgets_the_pauses() {
    let (now, mut link) = (Instant::now(), Link::default());
    for _ in 0..4 { check(&mut link, false, Err(silent()), now); }
    link.start_over(Some(now));
    assert_eq!((link.phase(Claude, &ready()), link.due(), link.reason()), (Phase::Checking, Some(now), None));
    check(&mut link, false, Err(silent()), now);
    assert_eq!(link.due(), Some(now + Duration::from_secs(5)));
    check(&mut link, false, Ok(()), now);
    link.request_done(Err(&Failure::account_changed()), now);
    assert_eq!((link.phase(Claude, &ready()), link.due()), (Phase::Checking, Some(now)));
}
#[test]
fn an_opened_window_checks_what_does_not_work_and_old_lists() {
    let (now, mut link) = (Instant::now(), Link::default());
    check(&mut link, false, Ok(()), now);
    link.window_opened(Claude, &ready(), now + Duration::from_secs(3599));
    assert_eq!(link.due(), None);
    let later = now + Duration::from_secs(3601);
    link.window_opened(Claude, &ready(), later);
    assert_eq!(link.due(), Some(later));
    let mut absent = Link::default();
    absent.window_opened(Chatgpt, &ProviderState::default(), now);
    assert_eq!(absent.due(), None);
}
#[test]
fn translation_keeps_its_queue_for_two_pauses() {
    let (now, mut link) = (Instant::now(), Link::default());
    for keep_queue in [true, true, false] {
        check(&mut link, false, Err(silent()), now);
        assert_eq!(link.wait(Claude, Phase::Unavailable, false), Some(Wait { text: Some("Перевод ждёт: Claude Code не отвечает".into()), keep_queue }));
    }
    let text = |phase, own_model| link.wait(Chatgpt, phase, own_model).map(|wait| (wait.text, wait.keep_queue));
    assert_eq!(text(Phase::Checking, false), Some((None, true)));
    assert_eq!(text(Phase::Auth, false), Some((Some("Перевод ждёт: открыта страница входа".into()), true)));
    assert_eq!(text(Phase::SignedOut, false), Some((Some("Перевод ждёт: нужен вход в ChatGPT".into()), false)));
    assert_eq!(text(Phase::Missing, false), Some((Some("Перевод ждёт: ChatGPT не найден".into()), false)));
    assert_eq!(text(Phase::Model, false), Some((Some("Перевод ждёт: выбери модель".into()), false)));
    assert_eq!(text(Phase::Model, true), None, "у перевода своя модель");
    for phase in [Phase::Working, Phase::Limits, Phase::ExtraUsage] { assert_eq!(text(phase, false), None); }
    link.start_over(None);
    check(&mut link, false, Err(Failure::unsuitable("Нужна личная подписка")), now);
    assert_eq!(link.wait(Claude, Phase::Unsuitable, false).unwrap().text.as_deref(), Some("Перевод ждёт. Нужна личная подписка"));
}
```

- [ ] **Шаг 2: Запустить.** `... test --lib connection:: --quiet` → не собирается: модуля нет.
- [ ] **Шаг 3: Написать `Link` и `Links` по правилам выше.**
- [ ] **Шаг 4: Проверить.** Та же команда → `ok`, затем все тесты Rust.

---

### Task 7: `lib.rs` — проверки в фоне, ответ после проверки, состояние на карточке

**Файлы:**
- Изменить: `src-tauri/src/lib.rs`, `core.rs`, `providers.rs`, `providers/chatgpt.rs`

**Связи:**
- Берёт: `Links`, `Check`, `Phase` (задача 6); `refresh_models(provider, cancel)`, `watch`, `login_claude`, `login_antigravity` (3, 5); `remember_model` (4).
- Даёт задаче 8: `Backend.links: Mutex<Links>`, `Backend::show_links(&self, app: &tauri::AppHandle)`, вызовы `request_done` в циклах перевода и сжатия. Окну: `ProviderState.{phase, overage_seen}`, `status` — причина или пустая строка; команда `check_services`.

```rust
impl Turns {
    /// The service for a check in the background: only when no request uses it. Nothing is cancelled for it.
    fn try_check(&self, provider: ProviderId) -> Option<Quiet>;
}
/// A check in the background owns the gate and the lane while this lives. Going, it wakes both loops.
struct Quiet { turns: Turns, gate: Option<OwnedMutexGuard<()>>, lane: Option<OwnedMutexGuard<()>> }

/// The turn of an answer and the phase of its service. A check of a working service is cancelled. For a silent service
/// the answer waits for the check on its way, or runs `check` under its own turn. `stop` ends either wait.
async fn turn_for_answer<F: Future<Output = ()>>(turns: &Turns, links: &Mutex<Links>, provider: ProviderId,
    phase: impl Fn() -> Phase, check: impl FnOnce() -> F, stop: impl Fn() -> bool) -> Result<(Hold, Phase), Failure>;
/// Why an answer cannot go in this phase, or None. `reason` is the line of the card.
fn not_ready(provider: ProviderId, phase: Phase, reason: &str) -> Option<Failure>;

impl Backend {
    fn phase(&self, provider: ProviderId) -> Phase;
    /// Puts the phases and their reasons into the window.
    fn show_links(&self, app: &tauri::AppHandle);
    /// Runs a started check under a turn already taken: catalog, `check_done`, card.
    async fn run_check(&self, app: &tauri::AppHandle, provider: ProviderId, check: Check);
}
fn spawn_checks(this: Arc<Backend>, app: tauri::AppHandle);
```

`turn_for_answer`: состояние Working — `cancel_check`, взять очередь ответа, и всё. Иначе `tried_by_hand`, запомнить `links.checks()`, взять очередь и, если состояние всё ещё не Working, а число законченных проверок не выросло, проверить самому. Так проверка, которой ответ дождался, второй раз не идёт. «Остановить» отменяет свою проверку её флагом и дожидается конца.

- [ ] **Шаг 1: Написать тесты в `turn_tests`.** `long_room()` там уже есть.

```rust
#[tokio::test]
async fn a_check_in_the_background_takes_only_a_free_service_and_wakes_the_rest() {
    let (folder, _session, turns) = long_room();
    let compressing = turns.try_compaction(ProviderId::Claude).unwrap();
    assert!(turns.try_check(ProviderId::Claude).is_none(), "сжатие не отменяется");
    assert!(turns.try_check(ProviderId::Chatgpt).is_some(), "другой сервис свободен");
    drop(compressing);
    turns.translate.notified().await; turns.compact.notified().await;
    let check = turns.try_check(ProviderId::Claude).unwrap();
    assert!(turns.try_translation(ProviderId::Claude).is_none());
    drop(check);
    let wait = Duration::from_millis(200);
    tokio::time::timeout(wait, turns.translate.notified()).await.expect("перевод разбужен");
    tokio::time::timeout(wait, turns.compact.notified()).await.expect("сжатие разбужено");
    fs::remove_dir_all(folder).unwrap();
}
#[tokio::test]
async fn an_answer_cancels_a_check_of_a_working_service() {
    let (folder, _session, turns) = long_room();
    let links = Mutex::new(Links::default());
    let check = links.lock().unwrap().of(ProviderId::Claude).check_started(false);
    let quiet = turns.try_check(ProviderId::Claude).unwrap();
    let background = tokio::spawn(async move {
        while !check.cancel.load(Ordering::Acquire) { tokio::time::sleep(Duration::from_millis(5)).await; }
        drop(quiet);
    });
    let own = AtomicU64::new(0);
    let turn = turn_for_answer(&turns, &links, ProviderId::Claude, || Phase::Working, || async { own.fetch_add(1, Ordering::AcqRel); }, || false);
    let (_hold, phase) = tokio::time::timeout(Duration::from_secs(2), turn).await.expect("ответ не ждёт проверку").unwrap();
    assert_eq!((phase, own.load(Ordering::Acquire)), (Phase::Working, 0));
    background.await.unwrap(); fs::remove_dir_all(folder).unwrap();
}
#[tokio::test]
async fn an_answer_waits_for_the_check_on_its_way_and_starts_no_other() {
    let (folder, _session, turns) = long_room();
    let links = Arc::new(Mutex::new(Links::default()));
    let check = links.lock().unwrap().of(ProviderId::Claude).check_started(false);
    let quiet = turns.try_check(ProviderId::Claude).unwrap();
    tokio::spawn({ let links = links.clone(); async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        links.lock().unwrap().of(ProviderId::Claude).check_done(&check, Err(&Failure::unavailable("Нет связи")), Instant::now());
        drop(quiet);
    } });
    let own = AtomicU64::new(0);
    let (_hold, phase) = turn_for_answer(&turns, &links, ProviderId::Claude, || Phase::Unavailable, || async { own.fetch_add(1, Ordering::AcqRel); }, || false).await.unwrap();
    assert_eq!((phase, own.load(Ordering::Acquire)), (Phase::Unavailable, 0), "неудача дошла до ответа без второй проверки");
    fs::remove_dir_all(folder).unwrap();
}
#[tokio::test]
async fn an_answer_checks_a_silent_service_itself_and_can_be_stopped() {
    let (folder, _session, turns) = long_room();
    let links = Mutex::new(Links::default());
    let works = AtomicBool::new(false);
    let phase = || if works.load(Ordering::Acquire) { Phase::Working } else { Phase::Unavailable };
    let (hold, after) = turn_for_answer(&turns, &links, ProviderId::Claude, phase, || async { works.store(true, Ordering::Release); }, || false).await.unwrap();
    assert_eq!(after, Phase::Working);
    // The service is taken: the next answer waits, and its button stops the wait.
    let stopped = turn_for_answer(&turns, &links, ProviderId::Claude, phase, || async {}, || true).await;
    assert_eq!(stopped.err().map(|failure| failure.kind), Some(FailureKind::Cancelled));
    drop(hold); fs::remove_dir_all(folder).unwrap();
}
```

  В `close_tests` вместо `the_answer_button_names_extra_usage_that_is_on` — `the_answer_button_says_what_is_missing`: `not_ready(Claude, Working, "")` → `None`; `Unavailable` и `Checking` → вид `Unavailable`, «Claude Code не отвечает. Попробуй ещё раз»; `SignedOut` → «Нужен вход в Claude Code»; `Limits` → «Осталось проверить доплату. Открой «Подключения»», у ChatGPT «Осталось проверить лимит. Открой «Подключения»»; `Model` → «Выбери модель Claude Code»; `Auth` → «Дождись входа в Claude Code»; `Missing` → «Claude Code не найден. Проверь путь к программе в настройках»; `ExtraUsage` и `Unsuitable` → `reason`.
- [ ] **Шаг 2: Запустить.** `... test --lib turn_tests --quiet` → не собирается: нет `try_check`, `turn_for_answer`.
- [ ] **Шаг 3: Написать `Quiet`, `turn_for_answer`, `not_ready`, `show_links`, `run_check`, `spawn_checks`.** `spawn_checks` держит по задаче и по `Notify` на сервис: спит до `due()`, но не дольше 60 с (сон компьютера), потом `try_check`; занято — ещё раз через 1 с. Неудача видна только на карточке.
- [ ] **Шаг 4: Перевести команды и запросы.** Всякое действие, которое берёт `turns.hold`, сначала зовёт `cancel_check`: проверка в фоне уступает.

| Место | Как теперь |
|---|---|
| `setup` | `watch`: `Retrying` → `links.retrying` и `show_links`. Claude и Antigravity: `check_now`. Прежние первые проверки убрать, запустить `spawn_checks` |
| `check_services` (новая команда, при открытии окна) | `window_opened` для каждого сервиса |
| `refresh_models` | При `view.busy` и закрытии отказ прежний. `cancel_check`, `check_started(true)`, `show_links`, `turns.hold`, `run_check`. `loading` не ставит. Возвращает `Ok`: результат виден на карточке, красной полосы нет |
| `connect_provider`, `connect_chatgpt` | Удача: `start_over(Some(now))` и проверка. Отмена или неудача: прежний вход на месте, `check_now`; неудача ещё и в красной полосе |
| `select_model`, `confirm_budget`, `confirm_claude_subscription` | `loading` на время действия, ошибка в красной полосе, потом `show_links` |
| `update_settings` | сменили путь: `configure_cli`, карточка с нуля, `start_over(Some(now))`; команда проверку не ждёт. Сменили сервис: `show_links` |
| `begin_generation` | сразу отказать, если не `can_answer()` или идёт короткое действие (`loading`). В задаче: `turn_for_answer` (`context_status` — «Проверяю Claude Code…»), потом `not_ready`, и только затем модель и размер запроса с карточки. В конце `request_done` |
| циклы перевода и сжатия | после каждого ответа сервиса, у сжатия — после каждой части: каталог на карточку, `request_done`, `show_links` |

- [ ] **Шаг 5: ChatGPT больше не ждёт галочку для списка моделей.** `ChatGpt::refresh` её не требует, `confirm_budget` не делает запроса, `select_model` работает без неё. Запрос к модели без галочки по-прежнему отклонён.
- [ ] **Шаг 6: Убрать прежние надписи.** `status` пишет только `show_links`: причина сбоя, `Catalog.note` (задача 10) или пустая строка. Прежние записи убрать из `begin_provider`, `provider_failed`, `finish_login`, `show_catalog`, `connect_provider` и `setup`. `cancel_login_wait` удалить вместе с тестом `cancelling_login_does_not_unlock_a_running_provider_operation`: после задачи 5 у каждого входа есть флаг отмены, `cancel_provider_login` только ставит его. Тесты `a_refused_background_request_shows_on_the_card_unless_a_login_owns_it` и `the_claude_card_carries_what_claude_code_said_about_extra_usage` проверяют поля и `Link::phase` вместо `status`.
- [ ] **Шаг 7: Проверить.** Тесты Rust, `run.ps1` → `ok`. Попросить пользователя закрыть While We Talk (вторая копия на той же папке не запустится), запустить `npm run tauri dev`: карточки Claude и Antigravity сами переходят из проверки в рабочее состояние, красной полосы нет.

---

### Task 8: Перевод и сжатие ждут сервис, а не останавливаются

**Файлы:**
- Изменить: `src-tauri/src/translation.rs`, `compaction.rs`, `session.rs`, `lib.rs`

**Связи:**
- Берёт: `Wait`, `Link::wait` (6); `show_links` (7).
- Даёт окну: `TranslationView.waiting: Option<String>`.

```rust
impl Translator {
    /// What the connection of the translating service says. None: translation may go.
    pub fn service_waits(&mut self, wait: Option<Wait>);
}
// translation: Finished { translated, given_up }; session: finish_translation(&Batch, Outcome) -> Result<(), String>
// compaction: Compactor::finish(&mut self, job: &Job, result: Result<(), Failure>)
```

- [ ] **Шаг 1: Написать тесты.** В `translation.rs` вместо `a_network_failure_is_retried_once_then_stops` и `a_batch_cancelled_for_an_answer_gives_back_the_retry_of_a_network_failure`:

```rust
fn waits(keep_queue: bool) -> Option<Wait> { Some(Wait { text: Some("Перевод ждёт: Claude Code не отвечает".into()), keep_queue }) }

#[test]
fn a_silent_service_keeps_the_phrases_of_two_pauses_and_misses_the_later_ones() {
    let entries = [said(1, "One."), said(2, "Two."), said(3, "Three."), said(4, "Four.")];
    let mut t = Translator::default();
    t.phrase_added("1");
    let batch = t.next_batch(ROOM, ProviderId::Claude, &entries[..1]).unwrap();
    assert_eq!(t.finish(&batch, Outcome::Failed(Failure::unavailable("Нет связи с Claude"))), Finished::default());
    t.service_waits(waits(true));
    t.phrase_added("2");
    assert!(!t.ready(ProviderId::Claude) && t.next_batch(ROOM, ProviderId::Claude, &entries[..2]).is_none());
    let view = t.view(&entries[..2]);
    assert_eq!((view.waiting.as_deref(), view.stopped, view.missed), (Some("Перевод ждёт: Claude Code не отвечает"), None, 0));
    t.service_waits(waits(false));
    t.phrase_added("3");
    t.request_missed();
    let view = t.view(&entries[..3]);
    assert_eq!((view.missed, view.missed_running), (3, false), "переводить нечем, нажатие ничего не ставит");
    t.service_waits(None);
    t.phrase_added("4");
    assert_eq!(ids(&t.next_batch(ROOM, ProviderId::Claude, &entries).unwrap()), ["4"], "пропущенные ждут кнопку");
}
#[test]
fn a_wait_for_the_service_outlives_a_change_of_room() {
    let mut t = Translator::default();
    t.service_waits(waits(true));
    t.phrase_added("1");
    t.reset();
    let entries = [said(2, "Two.")];
    t.phrase_added("2");
    assert!(t.next_batch(ROOM, ProviderId::Claude, &entries).is_none());
    t.service_waits(None);
    assert_eq!(ids(&t.next_batch(ROOM, ProviderId::Claude, &entries).unwrap()), ["2"]);
}
#[test]
fn only_a_refusal_stops_translation() {
    let entries = [said(1, "One.")];
    for failure in [Failure::unavailable("Нет связи"), Failure::signed_out("Вход истёк"), Failure::unsuitable("Не подходит"),
        Failure::missing("Не найден"), Failure::account_changed()] {
        let mut t = Translator::default();
        t.phrase_added("1");
        let batch = t.next_batch(ROOM, ProviderId::Claude, &entries).unwrap();
        t.finish(&batch, Outcome::Failed(failure.clone()));
        assert_eq!((t.view(&entries).stopped, t.view(&entries).missed), (None, 0), "{failure:?}");
    }
    let mut t = Translator::default();
    t.phrase_added("1");
    let batch = t.next_batch(ROOM, ProviderId::Claude, &entries).unwrap();
    t.finish(&batch, Outcome::Failed(Failure::refused("Достигнут лимит подписки")));
    assert_eq!(t.view(&entries).stopped.as_deref(), Some("Перевод остановлен: Достигнут лимит подписки"));
}
```

  Тесты `a_refusal_stops_live_translation_and_the_queue_becomes_missed` и `a_refusal_during_missed_work_stops_it_and_the_rest_waits_for_the_button` берут `Failure::refused(OVERAGE_ERROR)`, ожидания прежние.
  В `compaction.rs` вместо `a_network_failure_is_retried_once` — `a_silent_service_does_not_stop_the_compression`: после `Failure::unavailable` `view()` пуст, `next_job` сразу даёт новую работу.
  В `lib.rs` тест `background_compression_asks_what_the_answer_button_asks`: сервис есть только при `phase: Phase::Working`, при любой другой — `None`.
- [ ] **Шаг 2: Запустить.** `... test --lib translation:: --quiet` → не собирается: нет `service_waits`.
- [ ] **Шаг 3: Написать код.**
  - `finish` с любым видом, кроме `Refused`, возвращает фразы в очередь. `service_waits` без `keep_queue` очищает очередь и снимает нажатое «Перевести»; фразы, сказанные во время такого ожидания, в очередь не встают, и новое нажатие ничего не ставит. `reset` ожидание не трогает.
  - `RETRY_DELAY`, `retried` и `retry_after` удалить из перевода и сжатия, паузы в циклах `lib.rs` тоже.
  - `show_links` вычисляет `wait` для сервиса из настроек и отдаёт его `translator`. Стало можно — будит оба цикла.
  - Порядок в цикле перевода: `request_done`, `finish_translation`, `show_links`. Иначе возвращённые фразы не станут пропущенными на третьей паузе.
  - `continue_translation` и `translate_missed` сначала зовут `links.tried_by_hand(now)`, потом `show_links`.
  - `compaction_service` пускает только `Phase::Working`.
- [ ] **Шаг 4: Проверить.** Все тесты Rust → `ok`.

---

### Task 9: Вход ChatGPT на диске и одно продление на всех

**Файлы:**
- Создать: `src-tauri/src/providers/secret_file.rs`, `providers/chatgpt_login.rs`, `providers/fake_openai.rs`
- Изменить: `src-tauri/Cargo.toml` (у `windows` добавить `Win32_Security_Cryptography`), `providers.rs` (модули), вне git — `conn-check/Cargo.toml` (`chrono`, `windows`)

**Связи:**
- Берёт: `Failure`, `Events`; итог пробы 1.
- Даёт задачам 10 и 11 всё ниже. Файл входа — `chatgpt/login.dat` рядом с `registration.json`.

```rust
// secret_file.rs. Windows: CryptProtectData without prompts. Linux: plain, 0600 from its creation. Both: a temporary file, then rename.
pub(super) fn write(path: &Path, secret: &[u8]) -> Result<(), String>;
pub(super) fn read(path: &Path) -> Result<Option<Vec<u8>>, String>;      // None: no file

// chatgpt_login.rs
pub(super) const REQUEST_MARGIN: Duration = Duration::from_secs(95);
pub(super) const CHECK_MARGIN: Duration = Duration::from_secs(300);
#[derive(Clone)] pub(super) struct Endpoints { pub issuer: String, pub resource: String }   // Default: OpenAI
pub(super) type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;                                // seconds since 1970

/// The login as it lies on the disk. `Debug` says only which fields are filled.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Record {
    pub client_id: String, pub host_id: String, pub subject: String, pub email: Option<String>,
    pub id_token: Option<String>, pub access_token: Option<String>, pub refresh_token: Option<String>, pub scope: String,
    pub issued_at: i64, pub expires_at: i64, pub earliest_refresh_at: Option<i64>, pub budget_confirmed: bool,
}
/// The one login of the app: the client, its copies and the checks share it.
#[derive(Clone)] pub(super) struct LoginStore { /* Arc */ }
impl LoginStore {
    pub fn new(folder: PathBuf, http: reqwest::Client, endpoints: Endpoints, clock: Clock, events: Events) -> Self;
    /// Only after the room store is open: a second copy of the app must not spend the same key.
    pub fn load(&self);
    pub fn record(&self) -> Option<Record>;
    pub fn signed_in(&self) -> bool;
    pub fn unsaved(&self) -> bool;
    /// An access that lives longer than `margin`. Renews it when needed; a dropped wait does not stop the renewal.
    pub async fn access(&self, margin: Duration) -> Result<String, Failure>;
    /// OpenAI answered 401 to `used`: another access, renewed at most once for all who hold the same one.
    pub async fn after_unauthorized(&self, used: &str) -> Result<String, Failure>;
    pub fn replace(&self, record: Record);
    pub fn confirm_budget(&self) -> Result<(), Failure>;
    /// How long until a renewal in the background: 5 minutes before the end, never before `earliest_refresh_at`. None: no login.
    pub fn renewal_in(&self) -> Option<Duration>;
    /// The app closes: waits for a renewal on its way, up to 30 seconds, and starts no other.
    pub async fn settle(&self);
}
#[derive(Clone, Copy)] pub(super) enum Purpose { Renewal, Check, Model }
pub(super) fn refusal(purpose: Purpose, status: u16, body: &Value) -> Failure;

// fake_openai.rs, tests only: a TcpListener that remembers the requests and gives the answers put in line; none left: 500.
pub struct FakeOpenAi { pub endpoints: Endpoints }
pub struct Asked { pub form: HashMap<String, String>, pub bearer: Option<String> }
impl FakeOpenAi {
    pub async fn start() -> Self;
    pub fn answer(&self, path: &str, status: u16, body: String, delay: Duration);
    pub fn drop_next(&self, path: &str);
    pub fn asked(&self, path: &str) -> Vec<Asked>;
}
```

Правила, которых подписи не задают:

- Продление — своя задача `tokio::spawn` под общим замком. Взяв замок, она сверяет, не сменился ли доступ, пока ждала. Сначала запись на диск, потом память.
- «Мало осталось» — меньше `margin`, но не больше половины срока: иначе короткий доступ продлевался бы по кругу.
- Часы раньше `issued_at` — их перевели назад: срокам не верим, продлеваем сразу.
- `earliest_refresh_at` не наступил: доступ ещё жив — отдаём его, кончился — `Unavailable`. Число или строка RFC 3339; непонятное значение — `None`.
- Новый ключ продления из ответа с кодом 200 сохраняем всегда, даже если остальное непонятно. Нового нет — остаётся прежний.
- `SignedOut` стирает на диске и в памяти `access_token` и `refresh_token`, остальное остаётся. После `invalid_client` ещё и `registration.json` переименовать в `registration.old.json`.
- Не записалось — `unsaved()`, каждый `access` пробует записать снова.
- Код ошибки искать в `error` (строка) и в `error.code`.
- В правах записи нет `chatgpt.tokens.use.direct` — `access` отвечает `Unsuitable`, вход остаётся. Ответ без поля `scope` прав не меняет.
- О каждом продлении — событие `ProviderEvent::Renewed { seconds: f64, failure: Option<Failure> }`. `Serialize` у `ProviderEvent` убрать: окну события не уходят.

- [ ] **Шаг 1: Написать тест файла.** `a_secret_comes_back_and_is_not_readable_in_the_file`: записать `b"REFRESH-SECRET"`, прочитать то же; файла нет — `Ok(None)`; `#[cfg(windows)]` в сыром файле этих байтов нет; `#[cfg(unix)]` права `0o600`; вторая запись заменяет первую, временных файлов в папке не осталось.
- [ ] **Шаг 2: Написать тесты входа.** Помощники лежат в `fake_openai.rs`, ими пользуются и задачи 10, 11:
  - `store(name, left)` пишет запись и отдаёт `(folder, openai, login)` с часами на `NOW`. В записи `client_id` `oaiapp_test`, `access-1`, `refresh-1`, почта, `id_token`, нужные права, лимит подтверждён. Доступ выдан на час, осталось `left` секунд: `expires_at = NOW + left`, `issued_at = expires_at - 3600`;
  - `store_at(name, left, clock, earliest)` — то же, но часы показывают `clock`, а в записи стоит `earliest_refresh_at`;
  - `saved(&folder) -> Record` читает файл; `renewed(access, refresh: Option<&str>) -> String` — тело удачного продления на 3600 с, с нужными правами; `TOKEN` — `/api/accounts/oauth/token`.

```rust
#[tokio::test]
async fn two_requests_at_once_renew_the_login_once() {
    let (folder, openai, login) = store("together", 60).await;
    openai.answer(TOKEN, 200, renewed("access-2", Some("refresh-2")), Duration::from_millis(200));
    let (first, second) = tokio::join!(login.access(REQUEST_MARGIN), login.access(REQUEST_MARGIN));
    assert_eq!((first.unwrap().as_str(), second.unwrap().as_str()), ("access-2", "access-2"));
    let asked = openai.asked(TOKEN);
    assert_eq!(asked.len(), 1);
    let form = |name: &str| asked[0].form.get(name).map(String::as_str);
    assert_eq!((form("grant_type"), form("client_id"), form("refresh_token")), (Some("refresh_token"), Some("oaiapp_test"), Some("refresh-1")));
    assert_eq!((form("resource"), form("scope")), (Some(openai.endpoints.resource.as_str()), None));
    assert_eq!(saved(&folder).refresh_token.as_deref(), Some("refresh-2"));
}
#[tokio::test]
async fn a_stopped_answer_does_not_break_a_renewal_and_closing_waits_for_it() {
    let (folder, openai, login) = store("stopped", 60).await;
    openai.answer(TOKEN, 200, renewed("access-2", Some("refresh-2")), Duration::from_millis(400));
    assert!(tokio::time::timeout(Duration::from_millis(100), login.access(REQUEST_MARGIN)).await.is_err());
    login.settle().await;
    assert_eq!(saved(&folder).refresh_token.as_deref(), Some("refresh-2"));
    assert_eq!(login.after_unauthorized("access-2").await.unwrap_err().kind, FailureKind::Cancelled);
    assert_eq!(openai.asked(TOKEN).len(), 1, "при закрытии новое продление не начинается");
}
#[tokio::test]
async fn only_the_listed_codes_end_the_login() {
    for code in ["invalid_grant", "invalid_refresh_token", "token_expired", "refresh_token_expired", "refresh_token_invalidated", "refresh_token_reused", "invalid_client"] {
        for body in [json!({"error": code}), json!({"error": {"code": code}})] {
            let (folder, openai, login) = store("ended", 60).await;
            openai.answer(TOKEN, 400, body.to_string(), Duration::ZERO);
            assert_eq!(login.access(REQUEST_MARGIN).await.unwrap_err().kind, FailureKind::SignedOut, "{code}");
            let left = saved(&folder);
            assert_eq!((left.access_token, left.refresh_token), (None, None));
            assert!(left.id_token.is_some() && left.email.is_some() && !login.signed_in());
        }
    }
    for (status, body) in [(400, json!({"error": "invalid_request"})), (429, json!({})), (500, json!({})), (200, json!({"unexpected": true}))] {
        let (folder, openai, login) = store("silent", 60).await;
        openai.answer(TOKEN, status, body.to_string(), Duration::ZERO);
        assert_eq!(login.access(REQUEST_MARGIN).await.unwrap_err().kind, FailureKind::Unavailable, "{status}");
        assert_eq!(saved(&folder).refresh_token.as_deref(), Some("refresh-1"));
    }
    let (_, openai, login) = store("dropped", 60).await;
    openai.drop_next(TOKEN);
    assert_eq!(login.access(REQUEST_MARGIN).await.unwrap_err().kind, FailureKind::Unavailable);
    assert!(login.signed_in());
}
#[tokio::test]
async fn the_key_of_a_renewal_is_never_lost() {
    let (folder, openai, login) = store("no-new-key", 60).await;
    openai.answer(TOKEN, 200, renewed("access-2", None), Duration::ZERO);
    login.access(REQUEST_MARGIN).await.unwrap();
    assert_eq!(saved(&folder).refresh_token.as_deref(), Some("refresh-1"));
    openai.answer(TOKEN, 200, json!({"refresh_token": "refresh-3"}).to_string(), Duration::ZERO);
    assert_eq!(login.after_unauthorized("access-2").await.unwrap_err().kind, FailureKind::Unavailable);
    assert_eq!(saved(&folder).refresh_token.as_deref(), Some("refresh-3"));
}
#[tokio::test]
async fn a_login_without_the_right_to_the_subscription_stays_but_does_not_fit() {
    let (folder, openai, login) = store("scope", 60).await;
    openai.answer(TOKEN, 200, renewed("access-2", Some("refresh-2")).replace("chatgpt.tokens.use.direct", "other.right"), Duration::ZERO);
    for _ in 0..2 { assert_eq!(login.access(REQUEST_MARGIN).await.unwrap_err().kind, FailureKind::Unsuitable); }
    assert_eq!(saved(&folder).refresh_token.as_deref(), Some("refresh-2"));
}
#[tokio::test]
async fn a_clock_set_back_does_not_lock_the_login() {
    let (_, openai, login) = store_at("clock", 3000, NOW - 86_400, Some(NOW + 1800)).await;
    openai.answer(TOKEN, 200, renewed("access-2", Some("refresh-2")), Duration::ZERO);
    assert_eq!(login.access(REQUEST_MARGIN).await.unwrap(), "access-2");
}
#[tokio::test]
async fn a_renewal_does_not_come_before_its_time_or_in_a_circle() {
    let (_, openai, login) = store_at("early", 60, NOW, Some(NOW + 40)).await;
    assert_eq!(login.access(REQUEST_MARGIN).await.unwrap(), "access-1", "ещё живёт");
    assert_eq!(login.after_unauthorized("access-1").await.unwrap_err().kind, FailureKind::Unavailable);
    assert!(openai.asked(TOKEN).is_empty());
    let (_, openai, login) = store("short", 10).await;
    openai.answer(TOKEN, 200, renewed("access-2", None).replace("3600", "60"), Duration::ZERO);
    for _ in 0..3 { assert_eq!(login.access(REQUEST_MARGIN).await.unwrap(), "access-2"); }
    assert_eq!(openai.asked(TOKEN).len(), 1);
}
#[tokio::test]
async fn a_login_the_disk_does_not_take_works_from_memory_and_is_saved_later() {
    let (folder, openai, login) = store("disk", 60).await;
    let file = folder.join("login.dat");
    std::fs::remove_file(&file).unwrap(); std::fs::create_dir(&file).unwrap();
    openai.answer(TOKEN, 200, renewed("access-2", Some("refresh-2")), Duration::ZERO);
    assert_eq!(login.access(REQUEST_MARGIN).await.unwrap(), "access-2");
    assert!(login.unsaved());
    std::fs::remove_dir(&file).unwrap();
    login.access(REQUEST_MARGIN).await.unwrap();
    assert!(!login.unsaved() && saved(&folder).refresh_token.as_deref() == Some("refresh-2"));
}
#[tokio::test]
async fn the_next_run_reads_the_login_and_a_foreign_file_asks_to_sign_in() {
    let (folder, openai, _) = store("restart", 3000).await;
    let next = |folder: &Path| LoginStore::new(folder.into(), reqwest::Client::new(), openai.endpoints.clone(), Arc::new(|| NOW), Events::default());
    let login = next(&folder);
    assert!(!login.signed_in(), "до load файл не читается");
    login.load();
    assert!(login.signed_in() && login.record().unwrap().budget_confirmed);
    std::fs::write(folder.join("login.dat"), b"broken").unwrap();
    let login = next(&folder);
    login.load();
    assert!(!login.signed_in() && folder.join("login.dat").is_file());
}
```

- [ ] **Шаг 3: Написать тест таблицы отказов** `each_refusal_of_openai_has_its_own_kind`, проверяет `refusal(..).kind`:

| Для чего | Код и тело | Вид |
|---|---|---|
| Check, Model | 403 и `subscription_sharing_user_not_eligible`, `subscription_sharing_route_not_supported`, `chatpass_v2_scope_missing` | `Unsuitable` |
| Check, Model | 403 и `{"detail": "Forbidden"}`; 500; 503 и `subscription_sharing_usage_unavailable` | `Unavailable` |
| Check, Renewal | 429 | `Unavailable` |
| Model | 429 и `subscription_sharing_usage_limit_exceeded`; 429 без кода; 400 и `{"detail": "…"}`; 404 | `Refused` |

- [ ] **Шаг 4: Запустить.** `... test --lib chatgpt_login:: --quiet` → не собирается: модуля нет.
- [ ] **Шаг 5: Написать `secret_file.rs`, `fake_openai.rs`, `chatgpt_login.rs`.** Тексты: нет связи — «Нет связи с OpenAI»; 5xx — «Сервер OpenAI не отвечает»; 429 на проверке — «OpenAI просит подождать»; 403 без кода — «OpenAI не принимает запросы из этой сети»; 503 с кодом — «Подписка ChatGPT сейчас недоступна»; `user_not_eligible` — «Подписку этого аккаунта ChatGPT нельзя использовать в других приложениях»; `route_not_supported` и `chatpass_v2_…` — «OpenAI не разрешает этому входу обращаться к моделям. Войди снова»; лимит — «Достигнут лимит подписки ChatGPT или лимит приложения в её настройках»; другие 4xx — «OpenAI отклонила запрос. Проверь выбранную модель»; вход отклонён — «OpenAI больше не принимает сохранённый вход. Войди снова». Тело ответа в текст не попадает.
- [ ] **Шаг 6: Проверить.** Тесты Rust, Linux → `ok`.

---

### Task 10: Запросы ChatGPT на общем входе

**Файлы:**
- Изменить: `src-tauri/src/providers/chatgpt.rs`, `providers.rs`, `lib.rs` (`setup`, `spawn_checks`, `shutdown`), `core.rs`

**Связи:**
- Берёт: `LoginStore`, `Endpoints`, `Purpose`, `refusal`, `FakeOpenAi` (9).
- Даёт: `Providers::open_login(&self)`; `Providers::chatgpt_renewal_in(&self) -> Option<Duration>`; `Providers::build(registration_dir, agy_exe, work_dir, claude_exe, endpoints: Endpoints, clock: Clock)`, её зовёт `Providers::new`; `Catalog.note: Option<String>`.

```rust
impl ChatGpt {
    pub fn new(login: LoginStore) -> Self;
    /// Connected and confirmed as the shared login says; without a login there are no models.
    pub fn catalog(&self) -> Catalog;
    /// Sends what `build` makes with an access. A 401 renews the login once and repeats the request once.
    async fn send(&self, purpose: Purpose, margin: Duration, build: impl Fn(&str) -> reqwest::RequestBuilder) -> Result<reqwest::Response, Failure>;
}
```

- [ ] **Шаг 1: Написать тесты.** `connected(name) -> (PathBuf, FakeOpenAi, Providers)` — `Providers::build` с записью входа из задачи 9, `open_login()` и выбранной моделью `gpt-test`; `REPLY` — поток с одним `response.output_text.delta` «Готово» и `response.completed`; `MODELS` — `/v1/models`, `RESPONSES` — `/v1/responses`; `answer(&providers)` — `Providers::answer` для ChatGPT с вопросом «Вопрос», без снимков и без отмены.

```rust
#[tokio::test]
async fn a_401_renews_the_login_once_and_repeats_the_request_once() {
    let (_, openai, providers) = connected("401").await;
    openai.answer(RESPONSES, 401, "{}".into(), Duration::ZERO);
    openai.answer(TOKEN, 200, renewed("access-2", Some("refresh-2")), Duration::ZERO);
    openai.answer(RESPONSES, 200, REPLY.into(), Duration::ZERO);
    assert_eq!(answer(&providers).await.unwrap().text, "Готово");
    let bearers: Vec<_> = openai.asked(RESPONSES).into_iter().filter_map(|asked| asked.bearer).collect();
    assert_eq!(bearers, ["access-1", "access-2"]);
}
#[tokio::test]
async fn a_second_401_keeps_the_login_and_says_where_to_look() {
    let (folder, openai, providers) = connected("401-twice").await;
    openai.answer(RESPONSES, 401, "{}".into(), Duration::ZERO);
    openai.answer(TOKEN, 200, renewed("access-2", Some("refresh-2")), Duration::ZERO);
    openai.answer(RESPONSES, 401, "{}".into(), Duration::ZERO);
    let failure = answer(&providers).await.unwrap_err();
    assert_eq!((failure.kind, failure.text.as_str()), (FailureKind::Unsuitable, "OpenAI не принимает вход приложения. Проверь его доступ в настройках ChatGPT или войди снова"));
    assert_eq!(openai.asked(RESPONSES).len(), 2);
    assert!(providers.catalog_snapshot(ProviderId::Chatgpt).unwrap().connected && saved(&folder).refresh_token.is_some());
}
#[tokio::test]
async fn a_silent_openai_keeps_the_login_and_a_lost_one_shows_on_the_card() {
    let (_, openai, providers) = connected("copy").await;
    openai.answer(RESPONSES, 503, "{}".into(), Duration::ZERO);
    assert_eq!(answer(&providers).await.unwrap_err().kind, FailureKind::Unavailable);
    let card = || providers.catalog_snapshot(ProviderId::Chatgpt).unwrap();
    assert!(card().connected && card().budget_confirmed && !card().models.is_empty());
    // A compression goes on a copy of the client: the login it lost is lost for all.
    openai.answer(RESPONSES, 401, "{}".into(), Duration::ZERO);
    openai.answer(TOKEN, 400, json!({"error": "invalid_grant"}).to_string(), Duration::ZERO);
    let never = Arc::new(AtomicBool::new(false));
    assert_eq!(providers.compress(ProviderId::Chatgpt, "Сожми", never).await.unwrap_err().kind, FailureKind::SignedOut);
    assert!(!card().connected && card().models.is_empty());
}
```

  Ещё три: `the_login_is_read_only_after_open_login` — после `Providers::build` `connected == false`, после `open_login()` — `true`; `a_failed_stream_has_its_kind` — `response.failed` с `subscription_sharing_usage_limit_exceeded` и `response.incomplete` дают `Refused`, с незнакомым кодом — `Unavailable`; `an_unsaved_login_is_told` — при `unsaved()` в `catalog().note` стоит «Вход не сохранился: после перезапуска понадобится войти снова».
  Удалить: `an_expired_token_found_by_the_copy_signs_the_client_out_unless_it_signed_in_again`, `expired_token_invalidates_the_catalog_and_spending_confirmation`, `unauthorized_http_response_invalidates_auth_but_quota_and_network_errors_do_not`: их правила замысел отменил, новые стоят выше. Помощник `signed_in_account` собирает клиента на `LoginStore` с готовой записью (`replace`), подтверждение лимита теперь поле записи. Остальные тесты `chatgpt.rs` ждут прежнего.
- [ ] **Шаг 2: Запустить.** `... test --lib chatgpt:: --quiet` → не собирается: нет `Providers::build`.
- [ ] **Шаг 3: Написать код.** Поля `access_token`, `expires_at`, `subject`, методы `clear_credentials`, `detach`, `take_back`, `token`, `check_account_status` у `ChatGpt` удалить: копия делит вход с клиентом. `refresh` просит доступ с `CHECK_MARGIN`, запрос к модели — с `REQUEST_MARGIN`. Отмена проверяется и пока ждём продление. `connect` кладёт в общий вход полную запись с `refresh_token` через `replace`; саму процедуру входа меняет задача 11. `Providers::shutdown`: закрыть запросы, `login.settle()`, вход не стирать.
- [ ] **Шаг 4: `lib.rs`.** `open_login()` — сразу после `RoomStore::open`. Есть вход — каталог сразу на карточку (иначе до первой проверки там «Нужен вход») и `check_now`. В `spawn_checks`, если ChatGPT выбран, сбоя нет и `chatgpt_renewal_in()` кончился, идёт обычная проверка, не чаще раза в минуту. `Catalog.note` попадает в `status`, когда другой причины нет.
- [ ] **Шаг 5: Проверить.** Тесты Rust, `run.ps1`, Linux → `ok`.

---

### Task 11: ChatGPT — регистрация с нуля, «Выйти», «Войти другим аккаунтом»

**Файлы:**
- Изменить: `src-tauri/src/providers/chatgpt.rs`, `providers/chatgpt_login.rs`, `providers.rs`, `lib.rs` (команды, перенос регистрации в `setup`), `core.rs`

**Связи:**
- Берёт: `LoginStore`, `FakeOpenAi`, `Providers::build`; итог пробы 2.
- Даёт: `Providers::connect_chatgpt(&self, emit: EventSink, another_account: bool, cancel: Arc<AtomicBool>) -> Result<(), Failure>`; `Providers::sign_out_chatgpt(&self) -> Result<(), Failure>`; команды `connect_chatgpt(other_account: Option<bool>)` и `sign_out_chatgpt()`; `Catalog.registered: bool`, `Catalog.app_name: Option<String>` и те же поля в `ProviderState`.

```rust
/// registration.json. `client_id` stays at its old place: earlier versions of the app read it.
#[derive(Serialize, Deserialize)]
struct Registration { client_id: String, #[serde(default)] app_name: Option<String>, /** SHA-256 of the account. */ #[serde(default)] account: Option<String> }
pub(super) struct Identity { pub subject: String, pub email: Option<String> }
/// (id_token, jwks, client, nonce). A field of `ChatGpt`: the tests have no private key of OpenAI.
type Verify = Arc<dyn Fn(&str, &Value, &str, &str) -> Result<Identity, Failure> + Send + Sync>;
/// The code and the client id that came with it. `client: None`: a new registration, so a real id must come.
fn validate_callback(target: &str, state: &str, client: Option<&str>) -> Result<(String, Option<String>), String>;
/// LoginStore: cancels the key at OpenAI, then wipes login.dat. False: OpenAI did not confirm.
pub async fn sign_out(&self) -> Result<bool, Failure>;
```

- [ ] **Шаг 1: Написать тесты.** `newcomer(name) -> (PathBuf, FakeOpenAi, Providers)` — пустая папка, `Verify` берёт `subject` из выдуманного `id_token` вида `ID-<subject>`. `browser(extra)` — приёмник событий: разбирает адрес, сам открывает `redirect_uri` с `code`, `state` и `extra` и запоминает адрес. `sign_in(&providers, &openai, subject, another_account, extra) -> (Result<(), Failure>, url::Url)` ставит ответы на обмен кода (`access-<subject>`, `refresh-<subject>`, `ID-<subject>`) и ключи подписи и проходит вход. `json_file(&folder, name) -> Value` читает файл; `REVOKE` — `/api/accounts/oauth/revoke`.

```rust
#[tokio::test]
async fn a_new_person_is_registered_after_a_verified_login() {
    let (folder, openai, providers) = newcomer("new").await;
    let (result, page) = sign_in(&providers, &openai, "subject-a", false, &[("client_id", "oaiapp_new")]).await;
    result.unwrap();
    let asked = |name: &str| page.query_pairs().find(|(key, _)| key == name).map(|(_, value)| value.into_owned());
    assert_eq!((asked("client_id").as_deref(), asked("agent_name_hint").as_deref()), (Some("dynamic_agent_client"), Some("While We Talk")));
    assert_eq!(asked("id_token_hint"), None);
    assert_eq!(asked("ext_agent_host_id"), json_file(&folder, "host-id.json")["ext_agent_host_id"].as_str().map(str::to_owned));
    assert_eq!(openai.asked(TOKEN)[0].form["client_id"], "oaiapp_new");
    let registration = json_file(&folder, "registration.json");
    assert_eq!((registration["client_id"].as_str(), registration["app_name"].as_str()), (Some("oaiapp_new"), Some("While We Talk")));
    assert_eq!(registration["account"].as_str().map(str::len), Some(64));
    let card = providers.catalog_snapshot(ProviderId::Chatgpt).unwrap();
    assert!(card.connected && card.registered && !card.budget_confirmed);
}
#[tokio::test]
async fn a_login_without_a_real_registration_is_not_finished() {
    for extra in [&[][..], &[("client_id", "dynamic_agent_client")][..]] {
        let (folder, openai, providers) = newcomer("unfinished").await;
        assert!(sign_in(&providers, &openai, "subject-a", false, extra).await.0.is_err());
        assert!(!folder.join("registration.json").exists() && !folder.join("login.dat").exists());
        assert!(openai.asked(TOKEN).is_empty(), "код без регистрации не меняем");
    }
}
#[tokio::test]
async fn another_account_is_refused_by_the_usual_login_even_after_signing_out() {
    let (folder, openai, providers) = newcomer("other").await;
    let new = [("client_id", "oaiapp_new")];
    sign_in(&providers, &openai, "subject-a", false, &new).await.0.unwrap();
    let wrong = "Это другой аккаунт ChatGPT. Чтобы сменить аккаунт, нажми «Войти другим аккаунтом»";
    let (result, page) = sign_in(&providers, &openai, "subject-b", false, &[]).await;
    assert_eq!(result.unwrap_err().text, wrong);
    assert!(page.query_pairs().any(|(key, value)| key == "id_token_hint" && value == "ID-subject-a"));
    assert_eq!(saved(&folder).subject, "subject-a", "прежний вход цел");
    openai.answer(REVOKE, 200, String::new(), Duration::ZERO);
    providers.sign_out_chatgpt().await.unwrap();
    assert_eq!(sign_in(&providers, &openai, "subject-b", false, &[]).await.0.unwrap_err().text, wrong);
    // The button for another account registers anew under the same number of the installation and cancels the old key.
    let host = json_file(&folder, "host-id.json");
    sign_in(&providers, &openai, "subject-a", false, &[]).await.0.unwrap();
    openai.answer(REVOKE, 200, String::new(), Duration::ZERO);
    let (result, page) = sign_in(&providers, &openai, "subject-b", true, &[("client_id", "oaiapp_b")]).await;
    result.unwrap();
    assert!(page.query_pairs().any(|(key, value)| key == "client_id" && value == "dynamic_agent_client"));
    assert!(!page.query_pairs().any(|(key, _)| key == "id_token_hint"));
    assert_eq!((json_file(&folder, "registration.json")["client_id"].as_str(), json_file(&folder, "host-id.json")), (Some("oaiapp_b"), host));
    assert_eq!(openai.asked(REVOKE).last().unwrap().form["token"], "refresh-subject-a");
}
#[tokio::test]
async fn signing_out_leaves_only_the_registration_with_or_without_openai() {
    for (confirmed, note) in [(true, None), (false, Some("Вход стёрт на компьютере. OpenAI отмену не подтвердила. Отключить приложение можно в настройках ChatGPT"))] {
        let (folder, openai, providers) = newcomer("out").await;
        sign_in(&providers, &openai, "subject-a", false, &[("client_id", "oaiapp_new")]).await.0.unwrap();
        if confirmed { openai.answer(REVOKE, 200, String::new(), Duration::ZERO); }
        providers.sign_out_chatgpt().await.unwrap();
        let asked = openai.asked(REVOKE);
        assert_eq!(asked.len(), if confirmed { 1 } else { 3 });
        assert_eq!((asked[0].form["token_type_hint"].as_str(), asked[0].form["client_id"].as_str()), ("refresh_token", "oaiapp_new"));
        let mut left: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|file| file.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["host-id.json", "registration.json"]);
        let card = providers.catalog_snapshot(ProviderId::Chatgpt).unwrap();
        assert_eq!((card.connected, card.registered, card.note.as_deref()), (false, true, note));
    }
}
```

  Ещё два: `an_old_registration_without_an_account_takes_the_first_login` — `registration.json` из одного `client_id`: вход удаётся, в файле появляются отпечаток и имя `Local Speech Subscription Check`; `after_invalid_client_the_login_starts_from_scratch` — продление с `invalid_client`, следующий вход идёт с `dynamic_agent_client`.
  `callback_binds_state_and_registered_client` дополнить: `None` и настоящий `client_id` → код и он; `None` без него или с `dynamic_agent_client` → ошибка; `Some("oaiapp_a")` и чужой `client_id` → ошибка, как раньше.
- [ ] **Шаг 2: Запустить.** `... test --lib chatgpt:: --quiet` → не собирается: нет `sign_out_chatgpt`.
- [ ] **Шаг 3: Написать код.**
  - `agent_name_hint` идёт только вместе с `dynamic_agent_client`. `host-id.json` создаётся до первого входа: `urn:uuid:` и UUID версии 4 из `rand`. `registration.json` пишется только после проверенного входа, через временный файл.
  - Другой аккаунт узнаём по `account` в регистрации, а если его нет — по `subject` в записи входа.
  - Новый вход: `budget_confirmed = false`. При «другим аккаунтом» прежний ключ отменяется после того, как новая запись легла на диск.
  - `sign_out` берёт замок продления, пробует отменить ключ, при 5xx и обрыве ещё дважды через 1 и 3 с, потом стирает файл в любом случае.
  - Страница после входа: «Можно вернуться в While We Talk».
- [ ] **Шаг 4: `lib.rs`.** Перенос `registration.json` и `host-id.json` из старой рабочей папки в `setup` убрать. Событие `Authenticated` с «Ты вошёл в ChatGPT» убрать. Браузер не открылся — «Не удалось открыть браузер», без текста системной ошибки: в нём может быть адрес. `sign_out_chatgpt`: `cancel_check`, `turns.hold`, `start_over(None)`, `show_links`.
- [ ] **Шаг 5: Проверить.** Тесты Rust, Linux → `ok`.

---

### Task 12: Окно «Подключения» — новые состояния и кнопки

**Файлы:**
- Изменить: `src/types.ts`, `src/provider-connection.ts`, `src/ui-state.ts`, `src/connection-card.tsx`, `src/connections-dialog.tsx`, `src/provider-panel.tsx`, `src/room-language-bar.tsx`, `src/app.tsx`, `src/answer-panel.tsx`, `src/testing/entry.tsx`
- Изменить тесты: `src/provider-connection.test.mjs`, `connections.test.mjs`, `ui-state.test.mjs`, `command-pending.test.mjs`; `tools/browser-check/connections.spec.mjs`, `translation.spec.mjs`, `minimal-design.spec.mjs`

**Связи:**
- Берёт из Rust: `ProviderState.{phase, status, overageSeen, registered, appName}`, `TranslationState.waiting`, команды `check_services`, `connect_chatgpt { otherAccount }`, `sign_out_chatgpt`.

```ts
export type Phase = 'working' | 'checking' | 'unavailable' | 'limits' | 'extraUsage' | 'model' | 'auth' | 'signedOut' | 'missing' | 'unsuitable';
// provider-connection.ts: the only place with the labels
export function connectionPhase(id: ProviderId, provider: ProviderState): { label: string; step: number; canChoose: boolean; canAnswer: boolean };
```

- [ ] **Шаг 1: Переписать `provider-connection.test.mjs`.**

```js
const phases = {
  working: ['Работает', true, true], checking: ['Проверяю…', true, true], unavailable: ['Не отвечает, пробую снова', true, true],
  limits: ['Осталось проверить лимит', true, false], extraUsage: ['Включена доплата сверх подписки', true, false], model: ['Выбери модель', true, false],
  auth: ['Жду входа в браузере…', false, false], signedOut: ['Нужен вход', false, false], missing: ['Не найден', false, false], unsuitable: ['Не подходит', false, false],
};
test('every state has one label and its own rules', () => {
  for (const [phase, expected] of Object.entries(phases)) {
    const { label, canChoose, canAnswer } = connectionPhase('chatgpt', account({ phase }));
    assert.deepEqual([label, canChoose, canAnswer], expected, phase);
    assert.equal(providerReady('chatgpt', account({ phase })), expected[2], phase);
  }
  assert.equal(connectionPhase('claude', account({ phase: 'limits' })).label, 'Осталось проверить доплату');
});
```

- [ ] **Шаг 2: Дописать проверки карточки в `connections.test.mjs`.** По одной на строку:
  - `unavailable`: видна причина из `status`, список моделей доступен, «Выбрать для ответов» доступна;
  - `signedOut` и `registered` у ChatGPT: «Войти через ChatGPT» и «Войти другим аккаунтом»; без `registered` второй кнопки нет; `connected`: «Войти заново», «Войти другим аккаунтом», «Выйти»;
  - `limits` у ChatGPT: «Ответы расходуют подписку ChatGPT. Поставь в её настройках лимит 30% для приложения While We Talk и выключи платные кредиты», галочка и «Лимиты ChatGPT»; с `appName: 'Local Speech Subscription Check'` — это имя;
  - `extraUsage` и `overageSeen: true` у Claude: галочка «Доплата выключена»; `overageSeen: false`: галочки нет;
  - ни в одной карточке нет слов «Ты вошёл», «Ты подтвердил», «Проверить вход», «поставь её сам».
- [ ] **Шаг 3: Запустить.** `node --test` → новые проверки падают: надписи прежние.
- [ ] **Шаг 4: Изменить окно.**
  - `providerReady` — это `canAnswer`. «Выбрать для ответов» смотрит на `canChoose`. «Получить ответ» доступна в `checking` и `unavailable`; «Подключить модель» — только когда `canAnswer` нет.
  - `provider-panel.tsx`: точка горит при `working`, «Обновить модели» больше не ждёт галочку о лимите.
  - «Проверить вход» → «Проверить сейчас», доступна всегда, кроме `auth` и занятого приложения; у ChatGPT нужен вход.
  - Подтверждения без рода: «Лимит 30% проверен, платные кредиты выключены.», «Доплата сверх подписки выключена.» (если так сказал сам Claude Code — «Claude Code проверил: доплата сверх подписки выключена.»). Не ответил о доплате: «Claude Code не сообщил, выключена ли доплата сверх подписки. Выключи Extra usage в настройках Claude.» и галочка «Доплата выключена».
  - Кнопка Antigravity: путь А — «Войти через Antigravity», подсказка «Antigravity откроет страницу входа в браузере.»; путь Б — «Открыть Antigravity», «Войди в Antigravity. Приложение само заметит вход.».
  - `connections-dialog.tsx`: при открытии один раз `run('check_services')`.
  - `room-language-bar.tsx`: `waiting` на месте `stopped`; «Продолжить» рядом с ним только при `phase === 'unavailable'` у выбранного сервиса.
- [ ] **Шаг 5: Среда-подмена `testing/entry.tsx`.** `phase` считает одна функция из полей карточки; поверх неё `forcePhase(provider, phase, status)`. Команды `check_services`, `sign_out_chatgpt`, `connect_chatgpt` с `otherAccount`. `refresh_models` держит `phase: 'checking'` вместо `loading`.
- [ ] **Шаг 6: Браузерные проверки.** Прежние перевести на новые слова: «Готово» → «Работает», «Проверить вход» → «Проверить сейчас», `loading` → `phase`; тест `cancelling Antigravity waiting state…` — на отмену обычного входа. Новые:
  - окно открыто — `check_services` вызвана один раз;
  - `forcePhase('antigravity', 'unavailable', 'Нет связи')`: значок «Не отвечает, пробую снова», ответ запросить можно, красной полосы нет;
  - ChatGPT: «Выйти» → «Нужен вход», «Войти другим аккаунтом» передаёт `otherAccount: true`;
  - перевод: `translationState({ waiting: 'Перевод ждёт: Claude Code не отвечает' })` видно в шапке, «Продолжить» вызывает `continue_translation`;
  - окно 900×650: карточки с тремя кнопками не вылезают за край.
- [ ] **Шаг 7: Проверить.** Node, типы, `npm run build`, браузер → всё проходит. Снять карточки в состояниях «не отвечает», «нужен вход», «осталось проверить лимит» и посмотреть глазами.

---

### Task 13: Журнал, README, секреты и общая проверка

**Файлы:**
- Изменить: `src-tauri/src/journal.rs` (`Part::Connection` — «подключение»), `lib.rs`, `providers.rs` (тест), `README.md`

**Связи:**
- Берёт: `check_done -> bool` (6), `ProviderEvent::Renewed` (9), команды входа и выхода (11).

| Событие | Что пишем |
|---|---|
| `проверка` | только когда результат сменился: сервис, исход, длительность, код и причина отказа |
| `вход`, `выход` | сервис, исход; у выхода — подтвердила ли OpenAI отмену |
| `продление` | исход, длительность, код |
| `выбор` | сервис, модель |

- [ ] **Шаг 1: Написать тест на утечку** в `providers.rs`, `keys_and_the_email_stay_out_of_errors_events_and_debug_output`. Вход с узнаваемыми значениями: `ACCESS-SECRET`, `REFRESH-SECRET`, `ID-SECRET`, `SUBJECT-SECRET`, `CODE-SECRET`, `person@example.invalid`. Сервер-подмена повторяет их в каждом отказе, и в `error.code`, и в `error.message`, и в `detail`. Пройти: отказ продления, 403 на `/models`, 400 на `/responses`, отказ обмена кода при входе, неудачный выход. Собрать `format!("{failure:?}")`, `format!("{event:?}")`, `format!("{:?}", login.record())`, `catalog.note`. Ни одного из шести значений в собранном нет.
- [ ] **Шаг 2: Запустить.** Тест падает, если `Debug` у `ProviderEvent::AuthUrl` печатает адрес: он должен печатать только слово `AuthUrl`.
- [ ] **Шаг 3: Написать события журнала.** Строку для отказа строит одна функция `fn failure_details(failure: &Failure) -> Vec<(&'static str, String)>` из `code` и нашего `text`.
- [ ] **Шаг 4: README.**
  - Раздел «Подключения»: ChatGPT — вход в браузере без готовых файлов, лимит 30% один раз после входа, «Выйти» и «Войти другим аккаунтом»; Antigravity — вход из окна; Claude Code — «доплата» вместо Extra usage там, где речь о кнопках и надписях, галочка только если Claude Code промолчал. Фразу «Ни вход, ни галочку приложение не запоминает…» и «поставь её сам» убрать. Новый пункт «Если сервис не отвечает»: вход и модель остаются, приложение пробует само через 5, 15 секунд, минуту, потом каждые 5 минут.
  - «Перевод»: пункт «Остановка» — отличие «ждёт» от «остановлен» и что делает «Продолжить». «Сжатие»: после обрыва связи продолжается само.
  - «Что сохраняется»: вход ChatGPT лежит в `chatgpt\login.dat`; в Windows зашифрован, открыть его может только та же учётная запись на этом компьютере; в Linux не зашифрован, но доступен только владельцу; стереть — «Выйти».
  - Строка о профиле Linux: файлы регистрации готовить не нужно.
  - «Журнал»: пишет состояние подключений, без ключей и почты.
- [ ] **Шаг 5: Общая проверка.** Все команды из «Общих требований»: Rust, `run.ps1`, Linux, Node, типы, `npm run build`, браузер. Затем `git diff` целиком: нет имён людей, личных путей, ключей; изменены только файлы из плана.
- [ ] **Шаг 6: Живая проверка, с согласия пользователя.** Немного тратит подписку. Сборка приложения, затем:
  - вход в ChatGPT, перезапуск — вход и галочка на месте; ответ через 70 минут после входа;
  - сеть выключена на минуту во время перевода — в шапке «Перевод ждёт…», перевод вернулся сам;
  - «Получить ответ» посреди перевода Claude — Claude не отключился;
  - сон компьютера — вход на месте;
  - перезапуск — Claude не просит галочку о доплате;
  - если пользователь согласится ненадолго выйти из Antigravity — «Нужен вход», после входа «Работает».

  Что не проверено вживую, назвать в отчёте прямо.
