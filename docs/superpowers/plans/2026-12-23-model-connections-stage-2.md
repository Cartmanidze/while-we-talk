# Быстрый список, окно «Модели» и «Никто» (этап 2) — план работ

> **Для исполнителя:** обязательный навык — superpowers:subagent-driven-development или superpowers:executing-plans. Шаги отмечаются флажками (`- [ ]`).

**Цель:** модель или сервис меняются за два нажатия, не закрывая разговор; вход и лимиты собраны в одном окне «Модели»; расшифровка без модели — обычный режим, с него начинает новый человек.

**Устройство:** Rust помнит пометку «только расшифровка». Одна функция `chosen_service` решает, кому уходят ответы, итоги, перевод, сжатие и проверки. Сервис и модель меняет одна команда `choose_service`: сначала диск, потом клиент, при неудаче всё возвращается. В окне надписи и правила считают чистые функции `src/model-choice.ts`, а список и окно «Модели» только рисуют их.

**Технологии:** Rust (Tauri 2, tokio, serde), TypeScript и React 19, node:test, Playwright.

**Замысел:** `docs/superpowers/specs/2026-12-22-model-connections-design.md`: раздел «Этап 2», а также «Состояния сервиса», «Когда проверяем» и «Проверка». Исполнитель читает его вместе с планом. Раздел «Чего нельзя допустить» — часть требований к каждой задаче. Рисунки: `artifacts/models-window/` (в git их нет). Рисунок расходится с текстом замысла — верен текст.

## Общие требования

- В плане нет шагов коммита. Исполнитель не запускает `git commit` и `git push`: коммит делается только по отдельной просьбе пользователя. Вместо коммита после каждой задачи — строка в журнале работ.
- Работа идёт в основной папке на ветке `main`. В той же папке может работать другая сессия: менять только файлы из задач, перед прогоном тестов смотреть `git status`, чужие правки не трогать.
- **Точка сравнения.** Этап 1 может быть ещё не закоммичен. До первой правки скопировать `src/`, `src-tauri/src/`, `README.md`, `tsconfig.json` и `tools/browser-check/*.mjs` в `.superpowers/sdd/2026-12-23-model-connections-stage-2/base/`. Проверяющий получает `git diff --no-index` между копией и рабочей папкой.
- Номер версии не меняется. Выпуска нет.
- Порядок замков в `lib.rs`: `settings_lock` → `session` → `view` → `links`. Под замком `links` других не берут.
- `providers.rs` и `providers/` не зависят от остального приложения: их проверяет отдельная сборка `conn-check`.
- Числа из замысла: поиск — если моделей больше 12; список не выше 70% окна; лимит ChatGPT 30%. Размеры окна для проверок: 1220×820 и 900×650.
- Порядок везде один: «Никто, только расшифровка», Claude Code, ChatGPT, Antigravity.
- Строки «Своя модель» нет ни в списке, ни в окне, хотя она есть на рисунке: мёртвых кнопок не делаем.
- К человеку не обращаемся в мужском или женском роде. Тексты для него — по-русски, комментарии в коде — по-английски.
- Ключи, почта, номер аккаунта и адрес входа не попадают в журнал, тексты ошибок и git. Репозиторий открыт всем: имён людей и личных путей в нём нет.
- Каждый запрос к настоящей модели тратит лимит подписки: только с согласия пользователя. В аккаунты входит сам пользователь.
- Концы строк не менять. CRLF: `core.rs`, `lib.rs`, `session.rs`, `src/app.tsx`, `src/conversation-panel.tsx`, `src/styles.css`. Остальные и новые файлы — LF.
- Команды проверки, PowerShell, из корня проекта:
  - Rust: `cd src-tauri; & "$env:USERPROFILE\.cargo\bin\cargo.exe" test --lib --quiet` → `test result: ok`. В Bash сначала `export PATH="$HOME/.cargo/bin:$PATH"`.
  - Подключения с программой-подменой: `powershell -File artifacts\real-app-check\conn-check\run.ps1` → `test result: ok`.
  - Linux: `wsl.exe -d Ubuntu-22.04 -- bash /mnt/d/projects/voice-assistant-rust/artifacts/real-app-check/linux-check-parallel.sh`, в фоне → тесты Rust и Python проходят. Только Rust: `linux-rust-check.sh`.
  - Node: `node --test (Get-ChildItem src\*.test.mjs).FullName` → `fail 0`. Типы: `npx tsc --noEmit -p .` → пустой вывод.
  - Браузер: в фоне `npm run dev -- --port 1421 --strictPort`, затем `cd tools/browser-check; npx playwright test --workers=4` → все `passed`.
  - Независимые проверки запускать одновременно.

## Уточнения к замыслу

Решения этого плана, которых в замысле нет или которые его уточняют:

1. **Смена сервиса отменяет перевод и сжатие у прежнего**, а не только «Никто». Фразы забирает новый сервис. Иначе молчащий сервис держал бы перевод до двух минут.
2. **Новый выбор снимает остановку перевода и сжатия.** Если они остановились из-за отказа прежней модели, после выбора другой новые фразы снова переводятся, «Продолжить» нажимать не нужно. Пропущенные фразы по-прежнему ждут «Перевести». Другая модель у невыбранного сервиса ничего не снимает.
3. **«Выбрать модель» и «Открыть модели» открывают окно «Модели»**, а не список: там же и вход.
4. **Файл настроек испорчен** — приложение начинает с «Никто», как у нового человека.
5. **Поиск появляется, когда в списке показано больше 12 моделей всех сервисов вместе.** Пока в поле есть текст, строки «Никто» нет. Ничего не нашлось — «Ничего не найдено».
6. **Проверка, начатая при открытом списке, доходит до конца**, даже если список закрыли. Новых проверок при «Никто» после этого нет.
7. **Ссылка «Лимиты ChatGPT»** стоит не только в красной полосе, но и в шапке комнаты, если лимит остановил перевод.
8. **«Войти заново» и список шагов из карточек исчезают.** Сменить вход можно ссылкой «Войти другим аккаунтом».
9. **При «Никто» прежний ответ комнаты остаётся читаемым**, если панель развернуть.
10. `OVERAGE_ERROR` и `EXTRA_USAGE_ON` названы в замысле среди текстов на замену, но старых слов в них больше нет: их поправил этап 1. Зато такие слова есть в `not_ready`, `NOT_CONFIRMED`, `NOT_CONNECTED` — меняем их.
11. В замысле названа версия 0.9.0, сейчас вышла 0.10.0. Файл настроек у них одинаковый.
12. **Нажатие мышью не считается, если строка быстрого списка встала на своё место меньше полсекунды назад.** Оно только подсвечивает строку, следующее выбирает. Каталоги приходят, пока список открыт, и строки сдвигаются под указателем. Клавиатуру, чтец экрана, прокрутку и поиск правило не задерживает. Добавлено после проверки.
13. **Выбранной строки нет — подсвечена первая строка выбранного сервиса**, и только без неё первая доступная. Иначе Enter дважды на «Claude Code: нужен вход» выбирал бы «Никто». Добавлено после проверки.

## На что смотреть при проверке

Случаи, которые замысел подразумевает, но в его списке проверок их нет. Тест на каждый стоит в задаче, которой принадлежит код.

1. **«Никто» выбрали посреди идущего перевода.** Фраза не теряется: она становится пропущенной и ждёт «Перевести» (задача 2).
2. **С молчащего сервиса ушли, пока он переводил.** Его запрос отменён, те же фразы сразу берёт новый сервис (задача 3).
3. **Вход в браузере завершён, когда окно «Модели» уже закрыто или выбран другой сервис.** Стояло «Никто» — отвечать начинает сервис, в который вошли. Выбран другой сервис — он остаётся (задача 3).
4. **Каталог пришёл, пока список открыт.** Показанные модели остаются в своём порядке, подсветка не перескакивает на другую строку (задачи 5 и 6).
5. **На модель нажали дважды подряд.** Выбор один, а второе нажатие не попадает в «Получить ответ» под закрытым списком: это трата подписки (задача 6).

## Файлы

| Файл | За что отвечает |
|---|---|
| `src-tauri/src/core.rs` | пометка `only_transcription`, с чего начинает приложение, поля карточки |
| `src-tauri/src/lib.rs` | кто отвечает, одна команда выбора, когда идут проверки |
| `src-tauri/src/translation.rs`, `connection.rs` | отмена перевода у сервиса, порядок сервисов, тексты |
| `src-tauri/src/providers.rs`, `providers/{chatgpt_login,claude,antigravity,chatgpt}.rs` | почта аккаунта, текст лимита, тексты без старых названий |
| `src/model-choice.ts` (новый) | надпись кнопки, строки списка, поиск, порядок. Без React |
| `src/model-list.tsx` (новый) | кнопка у вкладок и список под ней |
| `src/models-dialog.tsx`, `src/service-row.tsx` (новые) | окно «Модели» и одна его строка |
| `src/service-state.tsx`, `src/error-banner.tsx` (новые) | значок с надписью состояния; красная полоса со ссылкой на лимиты |
| `src/app.tsx`, `answer-panel.tsx`, `room-language-bar.tsx`, `rooms-panel.tsx`, `controls-dialog.tsx`, `settings-dialog.tsx`, `room-trash-dialog.tsx`, `icons.tsx`, `styles.css` | откуда открывается, что видно при «Никто» |
| `src/provider-connection.ts`, `ui-state.ts`, `use-app-state.ts`, `types.ts`, `model-picker.tsx`, `translation-model-picker.tsx` | правила, сообщение приложению «список открыт», поля, выбор модели в строке |
| `src/testing/entry.tsx` | среда-подмена Rust для проверок окна |
| удаляются: `src/connections-dialog.tsx`, `connection-card.tsx`, `provider-panel.tsx`, `connections.test.mjs`, `tools/browser-check/connections.spec.mjs`, `connections-preview.mjs` | старое окно и «Кто ответит» |
| `README.md`, `artifacts/real-app-check/conn-check/live/live-check.mjs` (вне git) | описание и живая проверка |

---

### Task 1: Настройки помнят «только расшифровка»

**Файлы:** `src-tauri/src/core.rs`, `src-tauri/src/lib.rs` (только `run`), `src/types.ts`

**Связи:**
- Берёт: ничего.
- Даёт:

```rust
// Settings
/// Nobody answers, only transcription works. `provider` stays the last service.
#[serde(default)]
pub only_transcription: bool,

impl Settings {
    /// The settings the app starts with. `saved`: the settings file, if there is one.
    /// `chatgpt_registered`: OpenAI knows the app on this computer.
    pub fn at_start(saved: Option<&[u8]>, workspace: &Path, chatgpt_registered: bool) -> Self;
}
```

В окне: `Settings.onlyTranscription: boolean`, в `emptyState` — `false`.

- [ ] **Шаг 1: Написать тесты** в `core.rs`.

```rust
#[test]
fn a_new_person_starts_with_transcription_only() {
    for saved in [None, Some(&b"not json"[..])] {
        let settings = Settings::at_start(saved, Path::new("C:/test"), true);
        assert!(settings.only_transcription && settings.validate().is_ok(), "{saved:?}");
    }
}
#[test]
fn the_choice_of_an_earlier_version_stays() {
    // ChatGPT without a registration: nobody could sign in before, so no model was in use here.
    for (provider, registered, nobody) in [("claude", false, false), ("antigravity", false, false), ("chatgpt", true, false), ("chatgpt", false, true)] {
        let mut file = serde_json::to_value(Settings::defaults(Path::new("C:/test"))).unwrap();
        file.as_object_mut().unwrap().remove("onlyTranscription");
        file["provider"] = provider.into();
        file["claudeModel"] = "sonnet".into();
        let settings = Settings::at_start(Some(file.to_string().as_bytes()), Path::new("C:/test"), registered);
        assert_eq!((settings.provider.as_str(), settings.only_transcription, settings.claude_model.as_deref()), (provider, nobody, Some("sonnet")));
    }
}
#[test]
fn an_unknown_service_keeps_the_other_settings() {
    let mut file = serde_json::to_value(Settings::defaults(Path::new("C:/test"))).unwrap();
    file["provider"] = "own-model".into();
    file["whisperHint"] = "Омск".into();
    let settings = Settings::at_start(Some(file.to_string().as_bytes()), Path::new("C:/test"), true);
    assert_eq!((settings.only_transcription, settings.whisper_hint.as_str()), (true, "Омск"));
    assert!(settings.validate().is_ok(), "в файл уходит известный сервис");
}
#[test]
fn version_0_9_0_reads_the_new_file() {
    let mut settings = Settings::defaults(Path::new("C:/test"));
    settings.provider = "claude".into();
    settings.only_transcription = true;
    let file = serde_json::to_value(&settings).unwrap();
    // It requires these fields and one of its three services.
    for field in ["micEnabled", "systemEnabled", "micDeviceId", "systemDeviceId", "antigravityPath", "pythonPath", "cudaLibPath"] {
        assert!(file.get(field).is_some(), "{field}");
    }
    assert_eq!(file["provider"], "claude", "при «Никто» в файле остаётся последний сервис");
}
```

  Прежние `settings_reject_unknown_provider` (это `validate` для настроек из окна) и `load(b"not json").is_none()` остаются как есть.
- [ ] **Шаг 2: Запустить.** `... test --lib core:: --quiet` → не собирается: нет `at_start` и `only_transcription`.
- [ ] **Шаг 3: Написать код.** `defaults` ставит `false`. `load` при неизвестном сервисе ставит `provider` из `defaults`-значения `"chatgpt"` и пометку, остальное читает. `at_start`: файла нет или он не читается — `defaults` с пометкой; выбран `chatgpt` без регистрации — пометка.
- [ ] **Шаг 4: `run()`.** Вместо `Settings::load(...).unwrap_or_else(...)` — `Settings::at_start`; регистрация есть, если есть файл `config_dir/chatgpt/registration.json`. Перенос выбора из старого прототипа не трогать.
- [ ] **Шаг 5: Проверить.** Rust, Node, типы → всё проходит.

---

### Task 2: При «Никто» запросы не уходят, сервисы не тревожим

**Файлы:** `src-tauri/src/lib.rs`, `translation.rs`, `connection.rs`; `src/use-app-state.ts`, `src/app.tsx`, `src/connections-dialog.tsx`, `src/testing/entry.tsx`; `tools/browser-check/connections.spec.mjs`, `minimal-design.spec.mjs`

**Связи:**
- Берёт: `Settings.only_transcription` (1).
- Даёт:

```rust
/// Who answers, sums up, translates and compresses. None: only transcription.
fn chosen_service(settings: &Settings) -> Option<ProviderId>;
/// The service for «Получить ответ» and «Подвести итог», or what to say when nobody answers.
fn service_to_ask(settings: &Settings, summary: bool) -> Result<ProviderId, String>;
/// Checks in the background go while a service is chosen, or while the list or the window shows the services.
fn checks_allowed(settings: &Settings, shown: bool) -> bool;
fn check_nap(due: Option<Instant>, allowed: bool, now: Instant) -> Duration;
/// The next translation request for `provider`. None also when another choice was made since the loop looked:
/// a request begun after `Turns::leave` would be seen by nobody.
fn next_translation(session: &mut RoomSession, view: &Mutex<AppState>, provider: ProviderId) -> Option<Batch>;

impl Translator { pub fn cancel(&mut self, provider: ProviderId); }   // as Compactor::cancel; `pause` uses it
impl Turns {
    /// Nobody asks `provider` any more: its translation and background compression stop at once, nothing is waited for.
    /// The phrases come back to the queue. Called after the choice has changed.
    fn leave(&self, provider: ProviderId);
    /// `chosen` is asked under the lock of the session, for the same reason as in `next_translation`.
    fn background_job(&self, provider: ProviderId, budget: usize, chosen: impl FnOnce() -> bool) -> Option<(Lane, compaction::Job)>;
}
#[tauri::command]
fn show_services(shown: bool, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>);   // instead of check_services
```

В окне: `useAppState()` отдаёт ещё `showServices(shown: boolean): void`.

- [ ] **Шаг 1: Написать тесты** в `lib.rs`. Комната с переводом — как в `translation_waits_for_the_chosen_service_and_goes_on_when_it_works`, длинная комната — `long_room()`. Карточка Claude в состоянии `Working`.

```rust
#[test]
fn only_transcription_asks_no_service() {
    // the card of ChatGPT works, `provider` is "chatgpt"
    assert_eq!(chosen_service(&view.settings), Some(ProviderId::Chatgpt));
    view.settings.only_transcription = true;
    assert_eq!(chosen_service(&view.settings), None);
    assert_eq!(compaction_service(&view), None);
    assert!(!renewal_due(&view, Some(Duration::ZERO)));
    assert_eq!(service_to_ask(&view.settings, false).unwrap_err(), "Сейчас выбрана только расшифровка. Для ответа выбери модель");
    assert_eq!(service_to_ask(&view.settings, true).unwrap_err(), "Сейчас выбрана только расшифровка. Для итога выбери модель");
}
#[test]
fn services_are_checked_only_while_one_is_chosen_or_they_are_shown() {
    let now = Instant::now();
    assert_eq!(check_nap(Some(now), true, now), Duration::ZERO);
    assert_eq!(check_nap(Some(now + Duration::from_secs(5)), true, now), Duration::from_secs(5));
    assert_eq!((check_nap(Some(now), false, now), check_nap(None, true, now)), (CHECK_NAP, CHECK_NAP));
    let mut settings = Settings::defaults(Path::new("C:/test"));
    assert!(checks_allowed(&settings, false));
    settings.only_transcription = true;
    assert!(!checks_allowed(&settings, false) && checks_allowed(&settings, true));
}
#[test]
fn nobody_chosen_during_a_translation_leaves_the_phrase_missed() {
    let batch = next_translation(&mut session.lock().unwrap(), &view, ProviderId::Claude).unwrap();
    view.lock().unwrap().settings.only_transcription = true;
    turns.leave(ProviderId::Claude);
    assert!(batch.cancel.load(Ordering::Acquire));
    // apply_links, then finish_translation(&batch, Failed(Failure::cancelled())), then apply_links: both return false
    assert_eq!(view.lock().unwrap().translation, TranslationView { missed: 1, ..Default::default() });
    // a phrase said now is missed too, and «Перевести» sends nothing
    // add_speech, translate_missed(&room_id), apply_links → missed: 2, !translator.waiting()
    assert!(next_translation(&mut session.lock().unwrap(), &view, ProviderId::Claude).is_none());
    // the service is chosen again: apply_links returns true, a new phrase goes alone
    assert_eq!(batch.ids, [new_phrase_id]);
}
#[tokio::test]
async fn a_service_that_is_left_stops_its_compression_and_gets_no_new_one() {
    let (lane, job) = turns.background_job(ProviderId::Claude, BUDGET, || true).unwrap();
    turns.leave(ProviderId::Claude);
    assert!(job.cancel.load(Ordering::Acquire));
    // the job ends as cancelled, the lane is dropped
    assert!(turns.background_job(ProviderId::Claude, BUDGET, || false).is_none());
    assert!(turns.try_compaction(ProviderId::Claude).is_some(), "дорожка свободна");
}
```

- [ ] **Шаг 2: Запустить.** `... test --lib --quiet` → не собирается: нет новых функций.
- [ ] **Шаг 3: Заменить прямое чтение `view.settings.provider`.** Все места: `apply_links`, `renewal_due`, `spawn_translation`, `compaction_service`, `try_translation_now`, `begin_generation`. Без выбранного сервиса `apply_links` после цикла зовёт `service_waits(Some(Wait { text: None, keep_queue: false }))` и возвращает `false`. В `begin_generation` отказ `service_to_ask` стоит на месте нынешнего `provider_id(...)?`. `try_translation_now` без выбранного сервиса ничего не делает: кнопок перевода в шапке при «Никто» нет.
- [ ] **Шаг 4: Проверки.** Поле `Backend.services_shown: AtomicBool`. `spawn_checks` спит `check_nap(due, checks_allowed(...), now)`. `show_services(true)` делает то же, что делала `check_services`, и ставит поле; `show_services(false)` только снимает его; обе зовут `show_links`, он будит проверки. В `run()` проверка всем сервисам назначается, только если сервис выбран. `check_services` удалить, в том числе из `generate_handler!`.
- [ ] **Шаг 5: Порядок `connection::SERVICES`** — Claude, ChatGPT, Antigravity. Номера `service_slot` от него не зависят и не меняются.
- [ ] **Шаг 6: Окно.** `showServices` шлёт `invoke('show_services', { shown })` мимо `run` и ошибок не показывает: `run` отбросил бы быстрый повтор, и приложение думало бы, что список открыт. В `app.tsx` один эффект: `servicesShown && connected` → `true`, его очистка → `false`. Пока `servicesShown = connectionsOpen`. Эффект из `connections-dialog.tsx` убрать. Среда-подмена знает `show_services`.
- [ ] **Шаг 7: Браузер.** Вместо `check_services` проверки ждут `{ command: 'show_services', args: { shown: true } }` один раз при открытии и `{ shown: false }` один раз при закрытии.
- [ ] **Шаг 8: Проверить.** Rust, Linux Rust, Node, типы, `connections.spec.mjs`, `minimal-design.spec.mjs` → всё проходит.

---

### Task 3: Одна команда выбора

**Файлы:** `src-tauri/src/lib.rs`; `src/connection-card.tsx`, `src/provider-panel.tsx`, `src/app.tsx`, `src/testing/entry.tsx`

**Связи:**
- Берёт: `chosen_service`, `Turns::leave`, `next_translation` (2).
- Даёт:

```rust
/// Who answers and the six models belong to their own commands: they always come from `current`.
fn keep_choice(new: &mut Settings, current: &Settings);              // instead of keep_model_choices
fn answer_model_slot(settings: &mut Settings, provider: ProviderId) -> &mut Option<String>;
/// Changes the choice and saves it. `change` refuses before it changes anything. A choice that is not saved goes back,
/// the other settings stay. Returns the settings as they were.
fn change_choice(lock: &Mutex<()>, view: &Mutex<AppState>, change: impl FnOnce(&mut AppState) -> Result<(), String>,
    persist: impl FnOnce() -> Result<(), String>) -> Result<Settings, String>;
/// `model` becomes the model of `provider` for answers: one from its list or the one saved earlier.
fn put_model(view: &mut AppState, provider: ProviderId, model: &str) -> Result<(), String>;
/// Who answers from now on, and its model with it. Like `put_model`, refuses before it changes anything.
fn put_service(view: &mut AppState, provider: Option<ProviderId>, model: Option<&str>) -> Result<(), String>;
/// A sign-in is done: if nobody was chosen, its service answers from now on.
fn choose_after_login(lock: &Mutex<()>, view: &Mutex<AppState>, provider: ProviderId,
    persist: impl FnOnce() -> Result<(), String>) -> Result<Option<Settings>, String>;   // Some: chosen now, the settings as they were
/// A stop of translation or of background compression belonged to the model in use. A choice that changes the service
/// in use or one of its two models lifts both (`Translator::resume`, `Compactor::start_anew`).
fn lift_stops(session: &mut RoomSession, before: &Settings, now: &Settings);

#[tauri::command]
async fn choose_service(provider: Option<ProviderId>, model_id: Option<String>, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String>;
```

Из окна: `run('choose_service', { provider: ProviderId | null, modelId: string | null })`.

| Вызов | Что происходит |
|---|---|
| `provider: null` | «Никто». Последний сервис и все модели остаются в настройках |
| сервис без модели | отвечает этот сервис, его модель прежняя |
| сервис и сохранённая модель | то же. Клиента не трогаем, поэтому можно выбрать до каталога |
| сервис и другая модель из каталога | меняется всё сразу |
| модели нет ни в каталоге, ни в настройках | «Модель отсутствует в каталоге. Обнови список моделей.», ничего не изменилось |

- [ ] **Шаг 1: Написать тесты** в `lib.rs`. `choice(&view)` — помощник теста: сервис, пометка, модель Claude.

```rust
#[test]
fn a_service_and_its_model_are_chosen_together() {
    // provider "chatgpt", Claude lists sonnet and opus
    put_service(&mut view, Some(ProviderId::Claude), Some("opus")).unwrap();
    assert_eq!(choice(&view), ("claude", false, Some("opus")));
    put_service(&mut view, None, None).unwrap();
    assert_eq!(choice(&view), ("claude", true, Some("opus")));
    view.providers.claude.models.clear();
    put_service(&mut view, Some(ProviderId::Claude), Some("opus")).unwrap();
    assert_eq!(choice(&view), ("claude", false, Some("opus")), "сохранённую модель можно выбрать до каталога");
    view.settings.only_transcription = true;
    assert_eq!(put_service(&mut view, Some(ProviderId::Chatgpt), Some("gpt-gone")).unwrap_err(), "Модель отсутствует в каталоге. Обнови список моделей.");
    assert_eq!(choice(&view), ("claude", true, Some("opus")));
}
#[test]
fn a_choice_that_is_not_saved_goes_back() {
    // "chatgpt", nobody chosen; meanwhile the window got another opacity
    let saved = change_choice(&lock, &view, |view| put_service(view, Some(ProviderId::Claude), None),
        || { view.lock().unwrap().settings.window_opacity = 70; Err("Не удалось сохранить настройки".into()) });
    assert_eq!(saved.unwrap_err(), "Не удалось сохранить настройки");
    // provider "chatgpt", only_transcription true, window_opacity 70
    let refused = change_choice(&lock, &view, |_| Err("Дождись ответа или отмени его".into()), || panic!("нечего сохранять"));
    assert_eq!(refused.unwrap_err(), "Дождись ответа или отмени его");
}
#[test]
fn a_sign_in_chooses_its_service_only_when_nobody_was_chosen() {
    // nobody → Ok(Some(before)), "claude" answers, saved once
    // another service chosen meanwhile → Ok(None), it stays, `persist` is not called
    // the file cannot be written → the error, nobody again
}
#[test]
fn phrases_of_a_service_that_is_left_go_to_the_next_one() {
    let batch = next_translation(&mut session.lock().unwrap(), &view, ProviderId::Claude).unwrap();
    // put_service(Antigravity), turns.leave(Claude), finish_translation(&batch, Failed(Failure::cancelled())), apply_links
    let next = next_translation(&mut session.lock().unwrap(), &view, ProviderId::Antigravity).unwrap();
    assert_eq!((next.ids, next.provider), (batch.ids.clone(), ProviderId::Antigravity));
}
#[test]
fn only_a_change_of_the_model_in_use_lifts_the_stops() {
    // Claude refused a translation and a background compression: both stopped, the phrase is missed
    // another model of ChatGPT, which nobody asks now → translation_view().stopped and compaction_view() stay
    // each of these lifts both: another model of Claude for answers, another one for translation, another service, nobody
    assert_eq!(session.translation_view(), TranslationView { missed: 1, ..Default::default() }, "старая фраза ждёт «Перевести»");
    assert_eq!(session.compaction_view(), None);
}
```

  `model_choices_never_come_from_the_settings_form` → `the_choice_never_comes_from_the_settings_form`: к шести моделям добавить `provider` и `only_transcription`. В форме `"chatgpt"` и `false`, сейчас `"claude"` и `true` → остаётся `"claude"` и `true`.
- [ ] **Шаг 2: Запустить** → не собирается.
- [ ] **Шаг 3: Написать `choose_service`.** Порядок:
  1. Модель отличается от сохранённой — `begin_provider` и `hold_service` этого сервиса. Иначе ни того ни другого.
  2. `change_choice`. Замыкание сначала отказывает при `view.busy` или закрытии: «Дождись ответа или отмени его», убирает прежнюю ошибку, как `begin_action`, и зовёт `put_service`. Проверка нужна и после `begin_provider`: пока ждали этот сервис, мог начаться ответ прежнего.
  3. Модель другая — `clients.select_model`. Клиент отказал — прежний выбор возвращается той же `change_choice` и `keep_choice`.
  4. Отвечал другой сервис — `turns.leave(тот сервис)`, и при выборе «Никто» тоже.
  5. Журнал; под замком `session` — `lift_stops` и `sync_room`, он обновляет строку о сжатии; затем `show_links` (или `end_provider`) и `turns.wake()`.
- [ ] **Шаг 4: Перевести на `change_choice` остальные команды.** `select_model` идёт тем же путём, но через `put_model`: того, кто отвечает, она не меняет. `select_translation_model` — без клиента. Обе кончают пунктом 5. `finish_login`: вход удался — `choose_after_login` до того, как взят `view`; ошибка записи идёт в красную полосу, вход остаётся удачным; сервис выбран сейчас — пункт 5. Здесь `busy` не проверяем: вход мог завершиться, пока менялась комната.
- [ ] **Шаг 5: `update_settings`** зовёт `keep_choice` во всех трёх местах, где звала `keep_model_choices`, и сервис больше не меняет; запись «выбор» из неё уходит. Журнал: `выбор сервис=claude модель=sonnet`, без модели — `модель=нет`, при «Никто» — `выбор сервис=никто`. То же пишет вход, который выбрал сервис.
- [ ] **Шаг 6: Старое окно.** «Выбрать для ответов» и список «Сервис» зовут `choose_service` с `modelId: null`; при `onlyTranscription` ни одна карточка не выбрана. `changingSettings` учитывает `choose_service`. Среда-подмена: `choose_service`; `update_settings` не меняет сервис и пометку; удачный вход при «Никто» выбирает сервис.
- [ ] **Шаг 7: Проверить.** Rust, Linux Rust, `run.ps1`, Node, типы, браузер целиком → всё проходит.

---

### Task 4: Почта, ссылка на лимиты и тексты

**Файлы:** `src-tauri/src/providers.rs`, `providers/{chatgpt_login,claude,antigravity,chatgpt}.rs`, `core.rs`, `lib.rs`, `translation.rs`; `src/types.ts`, `src/error-banner.tsx` (новый), `src/provider-connection.ts`, `app.tsx`, `room-language-bar.tsx`, `controls-dialog.tsx`, `connections-dialog.tsx`, `room-trash-dialog.tsx`, `settings-dialog.tsx`, `src/testing/entry.tsx`; `tools/browser-check/translation.spec.mjs`

**Связи:**
- Берёт: `Record.email`, `LoginStore::catalog`, `LIMIT` из `chatgpt_login.rs`.
- Даёт:

```rust
/// The account of a login as the window shows it. `Debug` hides it: the address stays out of errors and the journal.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Account(pub String);
// Catalog and ProviderState: pub account: Option<Account>, only while ChatGPT is signed in
/// The words of a refusal for the limit of ChatGPT. The window puts the link to the limits next to them.
pub const CHATGPT_LIMIT: &str;                   // providers.rs, the only copy of the text
// AppState: pub limit_text: &'static str        = providers::CHATGPT_LIMIT
```

```tsx
// ProviderState.account?: string | null; AppState.limitText: string
/** The text is about the limit of ChatGPT. provider-connection.ts */
export function chatgptLimit(text: string | null | undefined, limitText: string): boolean;
/** The red bar. `limits`: opens the limits of ChatGPT, the link stands first, as OpenAI asks. null: no link. */
export function ErrorBanner({ error, limits, onDismiss }: { error: string | null; limits: (() => void) | null; onDismiss: () => void }): JSX.Element | null;
// RoomLanguageBar gets `limits: (() => void) | null` too: the limit stopped translation
```

- [ ] **Шаг 1: Тесты Rust.**
  - `the_account_shows_only_while_signed_in` (`chatgpt.rs`): после входа `catalog.account == Some(Account("person@example.invalid".into()))`; после «Выйти» и после отклонённого продления — `None`.
  - `keys_and_the_email_stay_out_of_errors_events_and_debug_output`: к собранным строкам добавить `format!("{catalog:?}")` после удачного входа.
  - `the_window_knows_the_words_of_the_limit` (`chatgpt.rs`): `refusal(Purpose::Model, 429, …).text == CHATGPT_LIMIT`.
  - `the_window_gets_the_fields_of_a_card_under_the_names_it_reads` (`core.rs`): добавить `account`.
  - Тесты текстов привести к таблице ниже. В тестах `translation.rs` лежит устаревшая копия `OVERAGE_ERROR` со словами «Проверить вход»: заменить её нынешним текстом из `claude.rs`.

| Где | Становится |
|---|---|
| `lib.rs`, `not_ready` | «Осталось проверить лимит. Открой «Модели»», «Осталось проверить доплату. Открой «Модели»» |
| `claude.rs`, `NOT_CONFIRMED` | «Осталось проверить доплату. Открой «Модели»» |
| `claude.rs`, `NOT_CONNECTED` | «Нужен вход в Claude Code. Открой «Модели»» |
| `claude.rs`, `LOGIN_EXPIRED` | «Вход в Claude Code истёк. Открой «Модели» и нажми «Войти»» |
| `providers.rs`, `missing_translation_model` | «Модель для перевода отсутствует в каталоге {service}. Выбери другую в окне «Модели»» |
| `providers.rs`, `ensure_open` | «Приложение закрывается» |
| `providers.rs`, `busy` | «Дождись окончания запроса или отмени его» |
| `translation.rs`, `NO_TRANSLATION` | «Модель дважды не вернула перевод. Выбери в окне «Модели» другую модель для перевода» |

- [ ] **Шаг 2: Тест окна** в `provider-connection.test.mjs`: `chatgptLimit` верна для самого текста и для «Перевод остановлен: » с ним; неверна для `null`, другого текста и пустого `limitText`.
- [ ] **Шаг 3: Запустить** → новые тесты падают.
- [ ] **Шаг 4: Написать код.** `ErrorBanner` заменяет одинаковую полосу в пяти местах. `limits` считает `app.tsx`: `run('open_provider_usage', { provider: 'chatgpt' })`, если `chatgptLimit(error, state.limitText)`. Надпись ссылки — «Лимиты ChatGPT», она стоит перед крестиком. В шапке комнаты такая же ссылка перед «Продолжить», если лимит остановил перевод.
- [ ] **Шаг 5: Браузер.** Среда-подмена: `limitText`, а `failNext(command, text?)` берёт и свой текст. Проверка `the limit of ChatGPT comes with a link to its settings`: отказ ответа с этим текстом → в полосе «Лимиты ChatGPT», нажатие шлёт `open_provider_usage`; отказ с другим текстом → ссылки нет; `translationState({ stopped: … })` с этим текстом → ссылка в шапке.
- [ ] **Шаг 6: Проверить.** Rust, `run.ps1`, Linux Rust, Node, типы, браузер → всё проходит.

---

### Task 5: Правила списка и кнопки

**Файлы:** создать `src/model-choice.ts`, `src/model-choice.test.mjs`; изменить `src/provider-connection.ts` (порядок `providerIds`: `claude`, `chatgpt`, `antigravity`), `src/ui-state.ts`, `src/ui-state.test.mjs`

**Связи:**
- Берёт: `Settings.onlyTranscription` (1), `connectionPhase`, `providerNames`.
- Даёт:

```ts
/** Who answers. null: nobody, only transcription. */
export function chosenService(settings: Settings): ProviderId | null;
/** The model saved for a service. It is known before the list of models comes. */
export function savedModel(settings: Settings, id: ProviderId): string | null;
/** «Claude Code: нужен вход»: the same words on the button, in the answer panel and in the summary. */
export function troubleLine(id: ProviderId, provider: ProviderState): string;
export function buttonLabel(state: AppState): { text: string; hint: string | null; retrying: boolean };

export type Row =
  | { kind: 'nobody'; key: string; selected: boolean; disabled: boolean }
  | { kind: 'model'; key: string; id: ProviderId; modelId: string; name: string; selected: boolean; gone: boolean; disabled: boolean }
  | { kind: 'service'; key: string; id: ProviderId; disabled: false }   // one line, opens the window on this service
  | { kind: 'usage'; key: string; disabled: false }
  | { kind: 'setup'; key: string; disabled: false };
export interface Group { id: ProviderId; name: string; phase: Phase; label: string; rows: Row[] }
export interface ModelList { notice: string | null; search: boolean; nobody: Row | null; groups: Group[]; setup: Row; empty: boolean }
/** The models shown since the list opened, by service. */
export type Shown = Partial<Record<ProviderId, string[]>>;
/** Shown models stay in their places, new ones go after them, vanished ones leave. */
export function keepShown(state: AppState, shown: Shown): Shown;
/** `saving`: a choice is being saved. `run` would drop a second one without a word, so the models wait. */
export function modelList(state: AppState, view: { shown: Shown; query: string; saving: boolean }): ModelList;
/** The rows the arrows go through, from top to bottom. */
export function reachable(list: ModelList): Row[];
```

`providerAvailable(state)` без второго параметра; при «Никто» — `false`.

- [ ] **Шаг 1: Написать `model-choice.test.mjs`.** Помощники теста:
  - `state({ chosen, saved, busy, claude, chatgpt, antigravity })` — все сервисы работают, отвечает Claude. `chosen: null` — «Никто». `saved` — сохранённая модель Claude. Модели заданы идентификаторами, имя — то же слово с большой буквы: у Claude `sonnet`, `opus`, `haiku`, у ChatGPT `astra`, `luna`, у Antigravity `flash`; выбрана первая.
  - `open(parts, query = '', saving = false)` — `modelList` только что открытого списка; `label(parts)` — `[text, hint, retrying]`; `marked(list)` — ключи выбранных строк; `kinds(list, id)` и `names(list, id)` — по строкам одного сервиса; `many(n)` — `n` разных идентификаторов.

```js
test('the button names the service and its model, or what is missing', () => {
  const expected = {
    working: ['Claude Code · Sonnet', null, false], checking: ['Claude Code · Sonnet', null, false],
    unavailable: ['Claude Code · Sonnet', 'Не отвечает, пробую снова', true],
    limits: ['Claude Code: осталось проверить доплату', null, false], extraUsage: ['Claude Code: включена доплата сверх подписки', null, false],
    model: ['Claude Code: выбери модель', null, false], auth: ['Claude Code: жду входа в браузере…', null, false],
    signedOut: ['Claude Code: нужен вход', null, false], missing: ['Claude Code: не найден', null, false], unsuitable: ['Claude Code: не подходит', null, false],
  };
  for (const [phase, words] of Object.entries(expected)) assert.deepEqual(label({ chosen: 'claude', claude: { phase } }), words, phase);
  assert.deepEqual(label({ chosen: 'chatgpt', chatgpt: { phase: 'limits' } }), ['ChatGPT: осталось проверить лимит', null, false]);
  assert.deepEqual(label({ chosen: null }), ['Только расшифровка', null, false]);
  // Before the list of models: the saved one by its id, and without it only the service.
  assert.equal(label({ chosen: 'claude', claude: { phase: 'checking', models: [], selectedModel: null }, saved: 'sonnet' })[0], 'Claude Code · sonnet');
  assert.equal(label({ chosen: 'claude', claude: { phase: 'checking', models: [], selectedModel: null }, saved: null })[0], 'Claude Code');
});
test('services keep one order and only the model that answers is marked', () => {
  const list = open({ chosen: 'chatgpt' });
  assert.deepEqual(list.groups.map(group => group.id), ['claude', 'chatgpt', 'antigravity']);
  assert.deepEqual(marked(list), ['chatgpt:astra']);
  assert.deepEqual(marked(open({ chosen: null })), ['nobody']);
});
test('a service that lacks something is one line, a silent one keeps its models', () => {
  for (const phase of ['limits', 'extraUsage', 'auth', 'signedOut', 'missing', 'unsuitable']) assert.deepEqual(kinds(open({ claude: { phase } }), 'claude'), ['service'], phase);
  for (const phase of ['working', 'checking', 'unavailable']) assert.deepEqual(kinds(open({ claude: { phase } }), 'claude'), ['model', 'model', 'model'], phase);
  // No list of models yet: the model chosen earlier; none was chosen: the line that opens the window.
  assert.deepEqual(names(open({ claude: { phase: 'unavailable', models: [] }, saved: 'opus' }), 'claude'), ['opus']);
  assert.deepEqual(kinds(open({ claude: { phase: 'checking', models: [] }, saved: null }), 'claude'), ['service']);
});
test('a model that left the catalog is a pale line, and nothing is marked', () => {
  const list = open({ chosen: 'claude', claude: { phase: 'model', selectedModel: null }, saved: 'sonnet-old' });
  const gone = list.groups[0].rows.find(row => row.gone);
  assert.deepEqual([gone.name, gone.disabled, gone.selected], ['sonnet-old', true, false]);
  assert.deepEqual(marked(list), []);
});
test('models that are shown keep their places while the list is open', () => {
  const before = keepShown(state({ claude: { models: ['opus', 'haiku'] } }), {});
  assert.deepEqual(keepShown(state({ claude: { models: ['sonnet', 'haiku', 'opus'] } }), before).claude, ['opus', 'haiku', 'sonnet']);
  assert.deepEqual(keepShown(state({ claude: { models: ['haiku', 'opus'] } }), before).claude, ['opus', 'haiku']);
});
test('the search comes with more than twelve models and looks at models and services', () => {
  // Two models of ChatGPT and one of Antigravity are there too.
  assert.equal(open({ claude: { models: many(9) } }).search, false);
  assert.equal(open({ claude: { models: many(10) } }).search, true);
  assert.deepEqual(open({}, 'claude op').groups.map(group => names({ groups: [group] }, group.id)), [['Opus']]);
  const nothing = open({}, 'нет такой');
  assert.deepEqual([nothing.nobody, nothing.groups, nothing.empty], [null, [], true]);
});
test('while a service is being checked by hand only its saved model may be chosen', () => {
  // A saved model is chosen without the client; another one would be refused: the client is taken.
  const list = open({ chosen: 'chatgpt', claude: { phase: 'checking', loading: true }, saved: 'sonnet' });
  assert.deepEqual(list.groups[0].rows.map(row => row.disabled), [false, true, true]);
});
test('an answer on its way locks the choice but not the way to the window', () => {
  const list = open({ busy: true, antigravity: { phase: 'signedOut' } });
  assert.equal(list.notice, 'Модель можно сменить, когда закончится ответ');
  assert.deepEqual(reachable(list).map(row => row.kind), ['service', 'setup']);
  // While a choice is being saved the models wait too, without the line about an answer.
  const saving = open({}, '', true);
  assert.deepEqual([saving.notice, reachable(saving).map(row => row.kind)], [null, ['setup']]);
});
test('the spending of ChatGPT is named only while it answers', () => {
  assert.equal(kinds(open({ chosen: 'chatgpt' }), 'chatgpt').at(-1), 'usage');
  for (const chosen of ['claude', null]) assert.ok(!kinds(open({ chosen }), 'chatgpt').includes('usage'));
});
```

  В `ui-state.test.mjs`: при `onlyTranscription: true` и работающем сервисе `providerAvailable`, `canRequestAnswer`, `canSummarizeRoom` — `false`, `canStartListening` — `true`.
- [ ] **Шаг 2: Запустить.** `node --test src/model-choice.test.mjs` → падает: нет файла.
- [ ] **Шаг 3: Написать код.**
  - Модели показывают состояния `working`, `checking`, `unavailable`, `model`.
  - `search`: показано больше 12 моделей или в поле уже есть текст. Иначе поле исчезло бы вместе с запросом, когда каталог стал короче.
  - `gone`: каталог есть, а сохранённой модели в нём нет. Эта строка стоит первой в своей группе.
  - Поиск делит запрос на слова: каждое должно быть в названии модели или сервиса, большие и маленькие буквы равны. Пустые группы при поиске скрыты, строка «Подключить или настроить…» остаётся.
  - `key` не зависит от места строки: `nobody`, `claude:sonnet`, `claude`, `usage`, `setup`.
  - Обычные импорты внутри файла — с расширением `.ts`, как в `ui-state.ts`: тест берёт файл без сборки.
- [ ] **Шаг 4: Проверить.** Node, типы, браузер (порядок карточек в старом окне сменился) → всё проходит.

---

### Task 6: Быстрый список

**Файлы:** создать `src/model-list.tsx`, `src/service-state.tsx`, `tools/browser-check/model-list.spec.mjs`; изменить `src/app.tsx`, `styles.css`, `src/testing/entry.tsx`, `tools/browser-check/minimal-design.spec.mjs`

**Связи:**
- Берёт: всё из `model-choice.ts` (5), `choose_service` (3), `showServices` (2).
- Даёт:

```tsx
/** The mark and the words of a state: a green dot, the sign of a new try or an empty circle. */
export function ServiceState({ id, provider }: { id: ProviderId; provider: ProviderState }): JSX.Element;
/** The button to the right of the tabs and the list under it. App keeps `open`: any window closes the list. */
export function ModelSwitch({ state, connected, open, pending, run, onOpen, onClose, onSetup }: {
  state: AppState; connected: boolean; open: boolean; pending: Set<string>; run: RunCommand;
  onOpen: () => void; onClose: () => void; onSetup: (service: ProviderId | null) => void;
}): JSX.Element;
```

- [ ] **Шаг 1: Написать `model-list.spec.mjs`.** Каждая проверка начинается с `readyProviders` и открытой комнаты. Кнопка: `getByRole('button', { name: /^Кто отвечает:/ })`, список: `getByRole('listbox', { name: 'Кто отвечает' })`.
  - `a model of another service is chosen in two clicks while listening`: идёт расшифровка; два нажатия → одна команда `choose_service { provider: 'chatgpt', modelId: 'chatgpt-example' }`, список закрыт, на кнопке «ChatGPT · GPT — пример», расшифровка идёт, история на экране.
  - `the keyboard walks the list`: Enter на кнопке открывает, подсвечена выбранная модель; стрелки, Home, End двигают подсветку и пропускают недоступные строки; Enter выбирает; Esc закрывает, фокус на кнопке; Tab закрывает.
  - `the list tells a screen reader what is chosen and how each service is`: у выбранной строки `aria-selected="true"`, группа называется «ChatGPT, не отвечает, пробую снова», `aria-activedescendant` указывает на подсвеченную строку.
  - `an answer on its way locks the models`: `delayAnswer(3000)`, ответ начат → список открывается, сверху «Модель можно сменить, когда закончится ответ», у моделей и «Никто» `aria-disabled="true"`, нажатие ничего не шлёт.
  - `a silent service keeps its models, a service without a login is one line`: `forcePhase('chatgpt', 'unavailable')` → модели видны, на кнопке значок повтора и подсказка «Не отвечает, пробую снова»; `forcePhase('antigravity', 'signedOut')` → одна строка, нажатие закрывает список и открывает окно.
  - `twenty five models fit a small window`: окно 900×650, у Claude 23 длинных названия, выбрана последняя → высота списка не больше 70% окна, список целиком в окне, выбранная строка видна без прокрутки, длинное название обрезано многоточием, ширина страницы не выросла; буквы, набранные сразу после открытия, попадают в поиск: по названию модели и по «chatgpt».
  - `nobody and back`: «Никто, только расшифровка» → на кнопке «Только расшифровка»; снова открыть и выбрать модель → всё как было.
  - `a choice that is not saved stays as it was`: `failNext('choose_service')` → ошибка в красной полосе, надпись на кнопке прежняя.
  - `the spending of ChatGPT stands under its models`: «Расходуется подписка ChatGPT», «Лимиты» шлёт `open_provider_usage`.
  - `everything that takes the place of the list closes it`: нажатие мимо, `hotkeyMenu`, F1, `hotkeyNewRoom`. Ctrl+Enter при открытом списке ответа не просит.
  - `the services are asked only while the list is open`: открыт → `show_services { shown: true }`, закрыт → `{ shown: false }`; «Подключить или настроить…» → окно открыто, последнее сообщение `{ shown: true }`.
  - `a catalog that comes while the list is open moves nothing`: подсвечена вторая модель Claude, `addModel` новой → порядок прежних тот же, новая последняя, подсвечена та же строка. Добавить ещё, чтобы стало больше 12 → появилось поле поиска, фокус в нём, подсветка на месте, Enter выбирает подсвеченную.
  - `a double click chooses once and asks for no answer`: `dblclick` по модели → одна `choose_service`, ни одной `request_answer`. Затем выбор одним нажатием и сразу `click` с `detail: 2` на «Получить ответ» → `request_answer` нет; через секунду обычное нажатие работает.
- [ ] **Шаг 2: Запустить** → падает: списка нет.
- [ ] **Шаг 3: Написать кнопку и список.**
  - Кнопка стоит на месте `current-model`: надпись `buttonLabel`, при `retrying` значок `refresh`, справа `chevron`. Имя для чтеца экрана: «Кто отвечает: {надпись}», подсказка через точку. `aria-haspopup="listbox"`, `aria-expanded`.
  - Список: `role="listbox"`, группы `role="group"`, строки `role="option"`. Фокус держит поле поиска, а без него сам список; поле появилось позже — фокус переходит в него. Подсветка — `aria-activedescendant` у элемента с фокусом. Она держится за `key` строки; строки больше нет — подсвечена выбранная, а без неё первая строка выбранного сервиса (уточнение 13). При открытии подсвечена выбранная строка и прокручена в видимую часть.
  - Место: `position: fixed` под кнопкой, правый край вровень с ней, ширина около 290 px, высота — меньшее из 70% окна и места до низа. При изменении размера окна место считается заново.
  - Строка пропавшей модели: «{идентификатор} — нет в каталоге», бледная.
  - Модель или «Никто» → `choose_service` и `onClose`. Строка сервиса → `onSetup(id)`, «Подключить или настроить…» → `onSetup(null)`. `saving` — это `pending.has('choose_service')`. «Лимиты» → `open_provider_usage`, список остаётся открытым.
  - Закрываясь, список возвращает фокус на кнопку: после выбора, Esc, перехода в окно (закрытое окно вернёт фокус туда же) и Tab, дальше фокус идёт сам. Исключение — нажатие мимо (`pointerdown` вне списка и кнопки): фокус там, куда нажали.
  - Второе нажатие двойного щелчка: после закрытия списка нажатием обработчик `click` на `window` в фазе захвата полсекунды глотает события с `detail > 1`.
  - Вид — как `models-B-list.png`: светлая поверхность, скругление, тень, линии между группами. Точка «Работает» — `--heard`. Без движения. Классы: `.model-switch`, `.model-list`, `.service-state`.
- [ ] **Шаг 4: `app.tsx`.** `modelsListOpen` закрывают: смена комнаты, `menuRequestId`, F1, открытие любого окна. `servicesShown = modelsListOpen || connectionsOpen`. Обработчик Ctrl+Enter ничего не делает, пока список открыт. `onSetup` пока открывает старое окно.
- [ ] **Шаг 5: Среда-подмена.** `delayAnswer(milliseconds)`.
- [ ] **Шаг 6: Контраст.** В `minimal-design.spec.mjs` проверить строку модели, выбранную строку, приглушённый заголовок и надпись состояния: не меньше 4,5.
- [ ] **Шаг 7: Проверить.** Node, типы, `npm run build`, браузер → всё проходит. Снять список в 1220×820 и 900×650, сравнить с рисунком глазами.

---

### Task 7: Окно «Модели» вместо «Подключений»

**Файлы:**
- Создать: `src/models-dialog.tsx`, `src/service-row.tsx`, `src/models-dialog.test.mjs`, `tools/browser-check/models.spec.mjs`, `tools/browser-check/models-preview.mjs`
- Изменить: `src/app.tsx`, `controls-dialog.tsx`, `rooms-panel.tsx`, `model-picker.tsx`, `translation-model-picker.tsx`, `provider-connection.ts` (`step` уходит), `icons.tsx` (значок `message`), `styles.css`, `provider-connection.test.mjs`, `command-pending.test.mjs`; `minimal-design.spec.mjs`, `rooms.spec.mjs`, `translation.spec.mjs`, `hotkeys.spec.mjs`, `model-list.spec.mjs`
- Удалить: `connections-dialog.tsx`, `connection-card.tsx`, `provider-panel.tsx`, `connections.test.mjs`, `connections.spec.mjs`, `connections-preview.mjs`

**Связи:**
- Берёт: `ServiceState` (6), `ErrorBanner` (4), `ProviderState.account` (4), `chosenService`, `savedModel` (5).
- Даёт:

```tsx
export function ModelsDialog({ open, focus, state, connected, pending, run, error, limits, onDismissError, onClose, onPrograms }: {
  open: boolean; /** The service the window was opened on. null: the chosen one. */ focus: ProviderId | null; state: AppState; connected: boolean;
  pending: Set<string>; run: RunCommand; error: string | null; limits: (() => void) | null; onDismissError: () => void; onClose: () => void; onPrograms: () => void;
}): JSX.Element;
export function ServiceRow({ id, state, connected, pending, run, expanded, onExpand, onPrograms }: {
  id: ProviderId; state: AppState; connected: boolean; pending: Set<string>; run: RunCommand;
  expanded: boolean; onExpand: (expanded: boolean) => void; onPrograms: () => void;
}): JSX.Element;
```

  `app.tsx`: `openModels(service: ProviderId | null): void`.

| Состояние | Справа в строке |
|---|---|
| `working`, `checking`, `unavailable`, `limits`, `extraUsage`, `model` | список моделей; без каталога — недоступный список с сохранённой моделью |
| `auth` | «Отменить» → `cancel_provider_login` |
| `signedOut`, `unsuitable` | «Войти», у ChatGPT «Продолжить с ChatGPT» |
| `missing` | «Указать программу» → `onPrograms` |

- [ ] **Шаг 1: Написать `models-dialog.test.mjs`** (отрисовка через `createServer` из vite, образец — `connections.test.mjs`). Проверки:
  - вступление «Расшифровка работает и без модели. Модель нужна для ответов, итогов и перевода.», заголовок «Кто отвечает», четыре кружка в порядке списка, отмечен один; под «Никто, только расшифровка» — «Вход не нужен»;
  - кружок доступен в состояниях из `canChoose`; выбранный сервис без входа остаётся отмеченным;
  - кнопка справа — по таблице, для каждого состояния и сервиса;
  - раскрыта строка `focus`, иначе выбранного сервиса; при «Никто» ни одна; при каждом открытии окна — заново;
  - под названием всегда надпись состояния, а причина из `status` — если она есть;
  - раскрытая строка: «Модель для перевода» с пустым выбором «Та же»; сохранённая модель, которой нет в каталоге, названа с припиской «— нет в каталоге»; то же в списке моделей для ответов;
  - ChatGPT: почта, «Лимиты ChatGPT», «Проверить сейчас», «Войти другим аккаунтом» (если `registered`), «Выйти» (если вход есть); без входа почты нет;
  - Claude: «Лимиты Claude», «Проверить сейчас», «Войти другим аккаунтом»; Antigravity: только «Проверить сейчас» и «While We Talk запрашивает ответы без дополнительных кредитов Antigravity.»;
  - тексты и галочки о лимите и доплате — те же, что проверял `connections.test.mjs` («ChatGPT asks once for its limit…», «Claude Code reports the paid use itself…»): перенести эти два теста на новую строку;
  - `state.busy` или `state.summaryBusy`: недоступны кружки, списки, вход и галочки; пока выполняется `choose_service`, недоступны кружки;
  - нигде нет «Подключени», «Проверить вход», «Войти заново», «ты вошёл», «ты подтвердил».
- [ ] **Шаг 2: Написать `models.spec.mjs`.** Перенести из `connections.spec.mjs` всё, что не про вид карточек: независимые входы, доплату Claude, галочку о лимите, отмену одного входа, проверку одного сервиса рядом с ответом, отменённый вход Antigravity, «Выйти» и другой аккаунт ChatGPT, свою модель у каждого сервиса. Добавить:
  - `the window opens from every place`: пункт «Модели» слева без открытой комнаты; «Подключить или настроить…» в списке; строка сервиса в списке → раскрыт он; «Настройки» → «Модели»;
  - `a model in a row does not change who answers`: выбор модели ChatGPT при отвечающем Claude → `select_model`, отвечает Claude;
  - `a sign-in without a chosen model makes its service answer`: «Никто» → вход в Claude → отмечен Claude; при выбранном ChatGPT вход в Claude ничего не меняет;
  - `a failed action says so in the window`: `failNext('refresh_models')` → полоса в самом окне;
  - `every state fits a small window`: 900×650, все десять состояний, строка раскрыта → нет горизонтальной прокрутки, кнопки целиком видны.
- [ ] **Шаг 3: Запустить** → падает.
- [ ] **Шаг 4: Написать окно.**
  - Кружок → `choose_service { provider, modelId: null }`. Список справа → `select_model`. `ModelPicker` остаётся простым `<select>`: поиск есть в быстром списке.
  - Нажатие входа раскрывает свою строку. Стрелка: `aria-expanded`, имя «Подробнее: Claude Code». Раскрыть можно любую, прежняя сворачивается.
  - Вход: Claude и Antigravity — `connect_provider`; ChatGPT — `connect_chatgpt { otherAccount: false }`. «Войти другим аккаунтом»: Claude — `connect_provider`, ChatGPT — `connect_chatgpt { otherAccount: true }`.
  - Правила блокировки прежние: `locked`, `changing`, `modelLocked`, `loginLocked` из `connection-card.tsx`; `canCheckNow` для «Проверить сейчас». `Confirmation`, `ChatGptLimit`, `ClaudePaidUse` переезжают в `service-row.tsx`.
  - Вид — как `models-A-window.png`: ширина около 640 px, линии между строками, выбранная с бежевым фоном и полосой слева. Классы: `.models-dialog`, `.service-row`.
- [ ] **Шаг 5: Откуда открывается.** Слева «Модели» между «Корзина» и «Настройки», значок `message`, в узком виде — `aria-label`. В «Настройках» на месте «Кто ответит»: «Кто отвечает: {надпись кнопки}» и кнопка «Модели». Список зовёт `openModels`, панель ответа — `openModels` выбранного сервиса; её тексты меняет задача 8. `servicesShown = modelsListOpen || modelsOpen`.
- [ ] **Шаг 6: Удалить старое** вместе со стилями `.connections-*`, `.connection-*`, `.provider-tabs`, `.model-section`, `.compact-model-row`. Перед удалением класса найти, кто ещё его использует.
- [ ] **Шаг 7: Поправить прежние проверки.** `translation.spec.mjs`: окно «Модели», «Та же». `rooms.spec.mjs`: в свёрнутой левой панели «Модели» доступны с клавиатуры. `hotkeys.spec.mjs`: `hotkeyMenu` закрывает окно «Модели» и открывает «Настройки». `model-list.spec.mjs`: строка сервиса раскрывает его в окне.
- [ ] **Шаг 8: Проверить.** Node, типы, `npm run build`, браузер → всё проходит. Снять окно (`models-preview.mjs`: 1220 и 900, все сервисы, «Никто»), сравнить с рисунком глазами.

---

### Task 8: «Никто» в комнате и что просит панель ответа

**Файлы:** `src/app.tsx`, `answer-panel.tsx`, `room-language-bar.tsx`, `styles.css`, `src/testing/entry.tsx`; создать `tools/browser-check/transcription-only.spec.mjs`; изменить `minimal-design.spec.mjs`, `models.spec.mjs`, `translation.spec.mjs`

**Связи:**
- Берёт: `chosenService`, `troubleLine` (5), `openModels` (7).
- Даёт: `AnswerPanel` — вместо `setupRequired` поле `setup: { title: string; text: string; action: string } | null`; `RoomLanguageBar` — `nobody: boolean`.

| Когда | Заголовок | Текст | Кнопка |
|---|---|---|---|
| «Никто» | «Модель не выбрана» | «Расшифровка работает и без неё» | «Выбрать модель» → `openModels(null)` |
| сервису чего-то не хватает | `troubleLine`, например «Claude Code: нужен вход» | `status` карточки, а без него «Расшифровка работает и без этого» | «Открыть модели» → `openModels(сервис)` |

Ответа в комнате ещё нет — заголовок и текст стоят на его месте. Ответ есть — он остаётся, а заголовок и текст идут одной строкой над кнопкой.

- [ ] **Шаг 1: Написать `transcription-only.spec.mjs`.** Среда-подмена: `firstRun()` — `onlyTranscription: true`, ни один сервис не подключён.
  - `a new person transcribes without choosing a model`: первый запуск → комната → «Начать расшифровку» → фраза в истории. За всё время ни одной из команд `connect_*`, `refresh_models`, `choose_service`, `show_services`; на экране нет «нужен вход».
  - `nobody folds the answer panel and gives the habit back`: панель была открыта → «Никто» → свёрнута, кнопки «Получить ответ» на полосе нет; развернуть → тексты таблицы, прежний ответ комнаты читается; выбрать модель → панель открыта, как раньше. То же для привычки держать её свёрнутой. `localStorage['wwt.answer-folded']` при «Никто» не меняется.
  - `translation keeps its setting and waits for a model`: перевод включён → «Никто» → галочка отмечена и недоступна, подпись «Перевод: нужна модель», состояния перевода и «Перевести» в шапке нет, `set_room_translation` не вызвана; выбрать модель → подпись прежняя, «Без перевода: 2» и «Перевести».
  - `a summary says that only transcription is chosen`: кнопка недоступна, под ней «Сейчас выбрана только расшифровка. Для итога выбери модель», даже если в комнате нет реплик.
  - `notes, preparation, screenshots and search work without a model`.
  - `Ctrl+Enter asks nothing while nobody is chosen`.
- [ ] **Шаг 2: Запустить** → падает.
- [ ] **Шаг 3: Написать код.**
  - `folded = nobody ? !nobodyOpen : answerFolded`. `nobodyOpen` живёт в `app.tsx`, не сохраняется и сбрасывается, когда меняется выбор. `foldAnswer` при «Никто» меняет только его.
  - Итог без выбранного сервиса: причина «Никто» идёт раньше прочих. Сервису чего-то не хватает: «{troubleLine}. Открой «Модели», чтобы подвести итог.».
  - `RoomLanguageBar`: при `nobody` галочка недоступна, `TranslationStatus` не показан.
- [ ] **Шаг 4: Прежние проверки.** «Подключить модель» → «Открыть модели», «Выбери, кто ответит» → «{сервис}: нужен вход»; окно открывается на этом сервисе.
- [ ] **Шаг 5: Проверить.** Node, типы, `npm run build`, браузер → всё проходит. Снять комнату при «Никто», сравнить с `models-only-transcription.png`.

---

### Task 9: README, уборка и общая проверка

**Файлы:** `README.md`; `src/settings-dialog.tsx`; `src-tauri/src/{core,lib,providers}.rs`, `providers/claude.rs`, `src/types.ts`, `src/testing/entry.tsx`, `src/provider-connection.test.mjs` (мёртвые поля); `artifacts/real-app-check/conn-check/live/live-check.mjs` (вне git)

**Связи:** берёт всё готовое.

- [ ] **Шаг 1: Убрать мёртвое.** Команду `open_usage_settings` (окно её не зовёт) и поле `catalog_source`/`catalogSource` (его показывала только старая карточка), вместе с его именем в тесте полей карточки в `core.rs`.
- [ ] **Шаг 2: Найти старые слова.** По `src`, `src-tauri/src`, `tools`, `README.md`: «Подключени» в названии окна, «Проверить вход», «Подключить модель», «Кто ответит», «Как для ответов», «Войти через», «Войти заново», `keep_model_choices`, `check_services`; глаголы мужского рода рядом с «ты»: «ты вошёл», «ты подтвердил», «написал ты», «говорил ты». Оставить: часть журнала «подключение», строку журнала `модель_перевода="как для ответов"`, сообщения «Подключаюсь к приложению…», «Подключение уже обновляется». `settings-dialog.tsx`: «While We Talk использует аккаунт, с которым выполнен вход в Antigravity.»
- [ ] **Шаг 3: README.**
  - «Первый разговор»: модель для расшифровки не нужна; за ответом — кнопка справа от вкладок или «Модели» слева.
  - Раздел «Подключения» → «Модели»: быстрый список (два нажатия, во время расшифровки можно, во время ответа нет, поиск, клавиши), окно, что значит каждое состояние, вход в каждый сервис, «Никто, только расшифровка» (что работает, что ждёт, что сервисы не запускаются, вход ChatGPT без продления живёт 30 дней).
  - «Язык и перевод»: «Модели» вместо «Настройки → Подключения», «Та же» вместо «Как для ответов», что бывает с переводом при «Никто» и при смене сервиса; «Перевод остановлен»: выбор другой модели включает его снова.
  - «Что сохраняется»: стереть вход ChatGPT — «Модели» → ChatGPT → «Выйти». «Журнал»: пишет и выбор «Никто».
  - Мужской род: «Так видно, где твоя речь, а где речь собеседника», «Модель будет ждать эти слова и писать их так, как они записаны в списке».
- [ ] **Шаг 4: Живая проверка с программами-подменами.** Лимит не тратится. В `live-check.mjs`: `show_services` вместо `check_services`, окно «Модели» вместо карточек. Новые шаги:
  - файла настроек нет → «Никто»; за 5 секунд ни одного запуска Claude Code и `agy`; список открыт → оба запущены;
  - `--chatgpt`, «Никто»: к серверу-подмене ни одного обращения, после открытия списка — одно;
  - в окне: модель другого сервиса за два нажатия; в журнале `выбор сервис=claude модель=sonnet`, затем `выбор сервис=никто`;
  - перевод идёт, выбрали «Никто» → программа остановлена, фраза «Без перевода», новых запусков нет;
  - вход при «Никто» → отвечает этот сервис; перезапуск помнит выбор.

  Ожидаемо: все шаги пройдены, в журнале нет ключей и почты.
- [ ] **Шаг 5: Намеренные поломки** (`artifacts/real-app-check/mutants/linux.sh`), каждую должен заметить хотя бы один тест: `chosen_service` не смотрит на пометку; `next_translation` не спрашивает выбор; `leave` ничего не отменяет; `change_choice` не возвращает прежнее; `choose_after_login` меняет чужой выбор; `load` отбрасывает файл с неизвестным сервисом.
- [ ] **Шаг 6: Общая проверка.** Все команды из «Общих требований» и `npm run build`. Затем весь список изменений, включая новые файлы: нет имён людей, личных путей, почты, ключей; изменены только файлы из плана.
- [ ] **Шаг 7: Свежий проверяющий.** Один новый помощник читает замысел, этот план, раздел «На что смотреть при проверке», журнал работ и `git diff --no-index` от точки сравнения. Важные замечания исправить: сначала тест, который падает.
- [ ] **Шаг 8: С согласия пользователя, немного тратит подписку.** Модель сменилась во время расшифровки: следующая фраза переведена новым сервисом. Туда же входит всё, что осталось с этапа 1: вход в ChatGPT и Antigravity внутри приложения, ответ через 70 минут, обрыв сети, сон компьютера. Что не проверено вживую, назвать в отчёте прямо.
