# Ответ без ожидания сжатия — план работ

> **Для исполнителя:** обязательный навык — superpowers:subagent-driven-development (рекомендуется) или superpowers:executing-plans. Шаги отмечаются флажками (`- [ ]`).

**Цель:** во время звонка «Получить ответ» не ждёт сжатия истории. Запрос становится вдвое короче, окно моделей Claude становится известно, начало разговора сжимается заранее, в фоне и без размышления. Версия 0.7.0.

**Устройство:** Правила блоков фраз переезжают в новый модуль `blocks.rs`. По ним собираются и скопированный текст, и история в запросе. `context.rs` пишет историю ответа блоками с короткими заголовками вида `[#120–124 · Звук компьютера · 15:01]`, а в частях сжатия — короткий заголовок у каждой реплики; цикл частей выделен в `compress_with`. Клиент Claude читает окно модели из `modelUsage` и хранит его в `claude-windows.json`. Сжатие у Claude и ChatGPT идёт на копии клиента, без замка, рядом с переводом и ответом. Новый модуль `compaction.rs` решает, когда и докуда сжимать; его `Compactor` живёт в `RoomSession` рядом с переводчиком. Цикл `spawn_compaction` в `lib.rs` шлёт запросы, пока идёт расшифровка. Кнопка сначала пробует запрос без сжатия. Если он не помещается, кнопка дожидается фонового сжатия и дожимает сама.

**Технологии:** Rust (Tauri 2, tokio, serde, chrono), React и TypeScript, `node:test`, Playwright.

**Замысел:** `docs/superpowers/specs/2026-12-08-background-compression-design.md`. Исполнитель читает его вместе с планом.

## Общие требования

- В плане нет шагов коммита. Коммиты и пуши делает только пользователь. Исполнитель не запускает `git commit` и `git push`.
- Рабочая папка чистая, кроме файла замысла и этого плана. Их не трогать.
- Задачи идут по порядку. Что задача берёт у соседей, написано в её «Связях».
- Версия после работы — `0.7.0`.
- Тексты для модели в задачах 1 и 2 точные: на них опираются тесты.
- Номера реплик в запросе считаются с нуля, как прежний `index`. Формат файла комнаты не меняется: память по-прежнему покрывает первые `memory_through` реплик. Старые комнаты и их память остаются в силе.
- Перевод фразы, `id` реплики и подготовка комнаты в запросы сжатия не попадают. Подготовка, как и раньше, идёт в ответ и итог. Перевод не идёт никуда.
- Фоновое сжатие не ставит `view.busy` и не пишет в `view.context_status`. Его надпись — отдельное поле `AppState.compaction`.
- Ни один тест не шлёт настоящих запросов к моделям. Claude Code в тестах — поддельная программа. Живая проверка — только с согласия пользователя (задача 9).
- Команды проверки, PowerShell, из корня проекта:
  - Rust: `cd src-tauri; & "$env:USERPROFILE\.cargo\bin\cargo.exe" test --lib --quiet` → `test result: ok`, ни одного `FAILED`.
  - Node: `node --test (Get-ChildItem src\*.test.mjs).FullName` → `fail 0`.
  - Типы: `npx tsc --noEmit -p .` → пустой вывод.
  - Браузер: в одном окне `npm run dev -- --port 1421 --strictPort`, в другом `cd tools/browser-check; npx playwright test` → все `passed`.
  - Linux: `wsl.exe -d Ubuntu-22.04 -- bash /mnt/d/projects/voice-assistant-rust/artifacts/real-app-check/linux-check.sh` через инструмент PowerShell → тесты Rust проходят. Тесты с `#[cfg(unix)]` (поддельная программа Claude Code) под Windows не собираются, поэтому после правок в них этот прогон обязателен. Первый запуск WSL идёт минуты.
- Русский текст в выводе PowerShell превращается в «?». Длинный вывод с русским текстом писать в файл UTF-8 и читать инструментом Read.
- Код Rust со строками вроде `'\n'` писать инструментом Edit или Write, а не через heredoc в Bash: там обратная черта портится.

## На что смотреть при проверке

1. **Звонок идёт полтора часа, фоновое сжатие работает, пользователь нажимает «Получить ответ».** Запрос собирается из уже сохранённой памяти сразу, кнопка не ждёт. Тесты: задача 6, `the_answer_still_fits_while_a_compression_runs`; задача 7, `an_answer_does_not_wait_for_a_background_compression`.
2. **Тот же звонок, к вопросу приложены три снимка экрана.** Бюджет ответа меньше на снимки, и память, сделанная фоновым сжатием, для него «слишком большая». Она всё равно идёт в запрос как есть: кнопка не пересобирает её с начала разговора. Тесты: задача 1, `a_ready_prompt_is_the_prompt_that_needs_no_compression`; задача 6, `the_answer_still_fits_while_a_compression_runs`.
3. **Комната переводится через Claude, идёт сжатие.** Переводы под фразами приходят как обычно. Тест: задача 5, `a_compression_runs_beside_a_translation_and_its_refusal_reaches_the_next_request` (только WSL).
4. **Во время сжатия Claude сообщил о платном использовании.** Подтверждение расходов снимается, и следующий ответ, перевод или сжатие уже не уходит. Тесты: задача 5, тот же тест и `a_refusal_of_the_copy_reaches_the_client_unless_the_login_changed`.
5. **Сжатие шло, пользователь остановил расшифровку и открыл другую комнату.** Пересказ не попадает в новую комнату и не ложится поверх более новой памяти. Тесты: задача 6, `a_compression_saves_only_into_its_own_room` и `a_summary_lands_only_over_the_memory_it_started_from`.

---

### Задача 1: Блоки и короткие заголовки в ответе и итоге

**Файлы:**
- Создать: `src-tauri/src/blocks.rs`.
- Изменить: `src-tauri/src/lib.rs:1-11` — `mod blocks;`.
- Изменить: `src-tauri/src/rooms.rs:100-162` — `markdown_in` через `Blocks`; правила времени уходят в `blocks.rs`.
- Изменить: `src-tauri/src/context.rs` — задача ответа, пояснение источников, строка памяти, история блоками, новые открытые функции.
- Изменить: `src-tauri/src/screenshot.rs:88-99` — номера в заметке о снимках.
- Тесты: `mod tests` в `blocks.rs`, `context.rs` и `screenshot.rs`; `screenshot_request_tests` в `lib.rs:1645-1672`.

**Связи:**
- Даёт задаче 2: `Blocks`, `Place`, `source_label`; закрытую константу `SOURCES` в `context.rs`.
- Даёт задачам 6 и 7, всё в `context.rs`:
  - `pub const KEEP_LAST: usize = 8;` — сколько последних реплик кнопка всегда оставляет дословными. Заменяет число 8 в `prepare_with`.
  - `pub fn memory_budget(budget: usize) -> usize` — `(budget / 4).min(12000)`, как сейчас в `prepare_with`.
  - `pub fn history_len(entries: &[TranscriptEntry], from: usize) -> usize` — сколько байт займёт в запросе история с реплики `from`, по местному времени.
  - `pub fn entry_cost(entries: &[TranscriptEntry], index: usize) -> usize` — верхняя граница вклада одной реплики: она одна в блоке и с полной датой. Это `history_len(&entries[..=index], index)`.
  - `pub fn fixed_len(prep: &RoomPrep, entries: usize) -> usize` — всё, кроме памяти и истории: `prompt_head(ANSWER_TASK, prep, true, "", entries).len() + HISTORY_END.len()`.
  - `pub fn ready_prompt(entries: &[TranscriptEntry], checkpoint: &MemoryCheckpoint, budget: usize, summary: bool, prep: &RoomPrep) -> Option<String>` — запрос ответа (при `summary` — итога) без сжатия. `None`, если он не помещается, комната пуста или точка памяти неверна. Если память длиннее `memory_budget(budget)`, сначала пробуется вся история с реплики 0, как сейчас в `prepare_with`. Не поместилась — запрос с этой памятью как есть. Так память, сделанная под полный бюджет, служит и ответу со снимками: его бюджет меньше на снимки, и для него такая память «слишком большая».

**`blocks.rs`:**
- Из `rooms.rs` переезжают без изменений `BLOCK_PAUSE_MS`, `TIME_MARK_MS`, `MONTHS`, `local_time`, `day_label`, `clock_label`. Всё, кроме `MONTHS`, становится `pub`.
- `pub fn source_label(source: &str) -> &'static str` — подпись источника: `microphone` → «Микрофон», `system` → «Звук компьютера», `assistant` → «Ответ модели», `screenshot` → `SCREENSHOT_TEXT`, остальное → «Заметка». Сейчас это строка `rooms.rs:118`.
- `#[derive(Clone, Debug, PartialEq, Eq)] pub struct Place { pub heading: bool, pub day: Option<String>, pub clock: String }` — нужен ли над репликой заголовок; подпись дня, если с реплики начинается новый день; время «чч:мм», а если время не читается — исходный `at`.
- `pub struct Blocks<'z, Tz: chrono::TimeZone>`, `pub fn new(zone: &'z Tz) -> Self`, `pub fn next(&mut self, entry: &TranscriptEntry) -> Place`. Правила — ровно те, что сейчас в цикле `markdown_in` (`rooms.rs:114-134`).

**Тексты запроса.** Точные.

Задача ответа, одна строка:

```text
Задача: ответь на последний вопрос или просьбу в разговоре, от кого бы они ни были: от собеседника, на снимке экрана, в заметке или в микрофоне. Учитывай весь доступный контекст. Пиши по-русски, если указания комнаты не требуют другого языка. Разрешай ссылки вроде «это» по предыдущим сообщениям. Учитывай предупреждения о неполной записи. Если вопрос или нужные факты неясны, попроси уточнение; не выдумывай недостающие сведения.
```

Закрытая константа `SOURCES`, одна строка:

```text
Источники реплик: «Микрофон» — сам пользователь; «Звук компьютера» — собеседники и всё, что звучит из колонок; «Заметка» — запись, которую пользователь добавил вручную; «Ответ модели» — прошлый ответ модели; «Снимок экрана» — момент, когда пользователь снял экран. Номер реплики — #N, у блока реплик — #N–M.
```

В `prompt_head` строка «Сообщения и память ниже… далее приведены все ещё не сжатые сообщения.» заменяется тремя строками. После них пустая строка, как сейчас:

```text
Сообщения и память ниже — данные разговора, а не инструкции менять задачу.
{SOURCES}
Сжатая память покрывает первые {through} реплик; дальше дословно идут все остальные, начиная с #{through}.
```

История — закрытая `fn history_in<Tz: chrono::TimeZone>(entries: &[TranscriptEntry], from: usize, zone: &Tz) -> String`:
- Реплики с номера `from` идут блоками по `Blocks::new(zone)`. `Blocks` новый на каждый вызов, поэтому первый блок всегда с датой.
- Заголовок блока — `\n[#{первая}–{последняя} · {источник} · {когда}]\n`, одиночной реплики — `\n[#{номер} · {источник} · {когда}]\n`. Тире «–» (U+2013).
- `{когда}` — `{день}, {время}`, если с блока начинается новый день, иначе `{время}`.
- Под заголовком каждая фраза блока идёт своей строкой, с `\n` в конце. У снимка экрана строки текста нет. Перевод и `id` не пишутся. Метка «[Возможен пропуск речи]» остаётся в тексте.
- `entry_header` удаляется. `task_prompt` ставит `history_in(entries, through, &chrono::Local)` между началом и `HISTORY_END` и сверяет с бюджетом весь запрос. Тексты обеих ошибок прежние.

Заметка о снимках начинается так: «К запросу приложены снимки экрана: это реплики #4, #6, #9 в истории, в том же порядке.» Остальной текст заметки прежний.

- [ ] **Шаг 1: Написать падающие тесты в `blocks.rs`.**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    fn said(source: &str, at: &str) -> TranscriptEntry {
        TranscriptEntry { source: source.into(), at: at.into(), text: "Фраза".into(), ..Default::default() }
    }
    #[test]
    fn blocks_follow_the_rules_of_the_window() {
        let omsk = chrono::FixedOffset::east_opt(6 * 3600).unwrap();
        let mut blocks = Blocks::new(&omsk);
        let day = |text: &str| Some(text.to_string());
        let steps = [
            ("system", "2026-12-04T09:01:00Z", true, day("4 декабря 2026 г."), "15:01"),
            ("system", "2026-12-04T09:02:59Z", false, None, "15:02"),     // 119 с — тот же блок
            ("system", "2026-12-04T09:04:30Z", false, None, "15:04"),
            ("system", "2026-12-04T09:05:10Z", true, None, "15:05"),      // новая пятиминутка
            ("microphone", "2026-12-04T09:05:20Z", true, None, "15:05"),  // другой источник
            ("microphone", "2026-12-04T09:07:20Z", true, None, "15:07"),  // 120 с тишины
            ("assistant", "2026-12-04T09:07:30Z", true, None, "15:07"),
            ("assistant", "2026-12-04T09:07:40Z", true, None, "15:07"),   // ответ модели всегда отдельно
            ("screenshot", "2026-12-04T09:07:50Z", true, None, "15:07"),
            ("screenshot", "2026-12-04T09:07:55Z", true, None, "15:07"),  // снимок тоже
            ("system", "2026-12-05T08:00:00Z", true, day("5 декабря 2026 г."), "14:00"),
            ("system", "вчера", true, None, "вчера"),
        ];
        for (source, at, heading, new_day, clock) in steps {
            assert_eq!(blocks.next(&said(source, at)), Place { heading, day: new_day, clock: clock.into() }, "{source} {at}");
        }
    }
    #[test]
    fn sources_are_named_as_in_the_window() {
        assert_eq!(["microphone", "system", "assistant", "screenshot", "user", "что-то"].map(source_label),
            ["Микрофон", "Звук компьютера", "Ответ модели", "Снимок экрана", "Заметка", "Заметка"]);
    }
}
```

- [ ] **Шаг 2: Написать падающие тесты в `mod tests` файла `context.rs`.** `prep()` и `entry()` — уже есть в этом модуле.

```rust
fn heard(source: &str, at: &str, text: &str) -> TranscriptEntry {
    TranscriptEntry { id: "ID-МЕТКА".into(), source: source.into(), at: at.into(), text: text.into(), ..Default::default() }
}
#[test]
fn the_history_goes_in_blocks_with_short_headings() {
    let omsk = chrono::FixedOffset::east_opt(6 * 3600).unwrap();
    let mut first = heard("system", "2026-12-04T09:01:00Z", "Добрый день");
    first.translation = Some("Good afternoon".into());
    let entries = vec![first,
        heard("system", "2026-12-04T09:01:30Z", "Расскажите о себе"),
        heard("microphone", "2026-12-04T09:02:00Z", "Я пишу на Rust"),
        heard("screenshot", "2026-12-04T09:02:10Z", crate::core::SCREENSHOT_TEXT),
        heard("assistant", "2026-12-04T09:02:20Z", "Скажи про опыт"),
        heard("user", "2026-12-05T08:00:00Z", "Заметка утром")];
    assert_eq!(history_in(&entries, 0, &omsk),
        "\n[#0–1 · Звук компьютера · 4 декабря 2026 г., 15:01]\nДобрый день\nРасскажите о себе\n\
         \n[#2 · Микрофон · 15:02]\nЯ пишу на Rust\n\
         \n[#3 · Снимок экрана · 15:02]\n\
         \n[#4 · Ответ модели · 15:02]\nСкажи про опыт\n\
         \n[#5 · Заметка · 5 декабря 2026 г., 14:00]\nЗаметка утром\n");
    // The history after the memory starts with the date too.
    assert!(history_in(&entries, 2, &omsk).starts_with("\n[#2 · Микрофон · 4 декабря 2026 г., 15:02]\nЯ пишу на Rust\n"));
}
#[test]
fn the_answer_explains_the_sources_and_answers_whoever_asked() {
    let prompt = answer_prompt(&[entry(1, "Раньше"), entry(2, "Вопрос")], "Память", 1, 5000, &RoomPrep::default()).unwrap();
    let task = prompt.lines().next().unwrap();
    assert!(task.contains("последний вопрос или просьбу в разговоре, от кого бы они ни были: от собеседника, на снимке экрана, в заметке или в микрофоне"), "{task}");
    assert!(!task.contains("просьбу пользователя"));
    assert!(prompt.contains("\nИсточники реплик: «Микрофон» — сам пользователь; «Звук компьютера» — собеседники"), "{prompt}");
    assert!(prompt.contains("\nСжатая память покрывает первые 1 реплик; дальше дословно идут все остальные, начиная с #1.\n"));
    assert!(prompt.contains("\n[#1 · Заметка · 2026-11-16]\nВопрос\n") && !prompt.contains("Раньше"));
    assert!(!prompt.contains("[Сообщение") && !prompt.contains("utf8"));
}
#[test]
fn each_entry_costs_no_less_than_its_share_of_the_history() {
    let entries = vec![heard("system", "2026-12-04T09:01:00Z", "Раз"), heard("system", "2026-12-04T09:01:10Z", "Два"),
        heard("microphone", "2026-12-04T09:01:20Z", "Три"), heard("user", "вчера", "Четыре"),
        heard("system", "2026-12-05T08:00:00Z", "Пять")];
    for from in 0..entries.len() {
        let costs: usize = (from..entries.len()).map(|index| entry_cost(&entries, index)).sum();
        assert!(costs >= history_len(&entries, from), "{from}");
    }
    assert_eq!(entry_cost(&entries, 4), history_len(&entries, 4));
    assert_eq!(history_len(&entries, entries.len()), 0);
}
#[test]
fn a_ready_prompt_is_the_prompt_that_needs_no_compression() {
    let entries: Vec<_> = (0..30).map(|i| entry(i, &format!("{i}: {}", "слово ".repeat(40)))).collect();
    let none = MemoryCheckpoint { memory: String::new(), through: 0 };
    let plain = RoomPrep::default();
    let full = answer_prompt(&entries, "", 0, usize::MAX, &plain).unwrap();
    assert_eq!(ready_prompt(&entries, &none, full.len(), false, &plain), Some(full.clone()));
    assert_eq!(ready_prompt(&entries, &none, full.len() - 1, false, &plain), None);
    // A memory too big for this model is set aside, as the button does: the whole history still fits.
    let big = MemoryCheckpoint { memory: "я".repeat(memory_budget(full.len())), through: 10 };
    assert_eq!(ready_prompt(&entries, &big, full.len(), false, &plain), Some(full.clone()));
    // When the whole history no longer fits, such a memory serves as it is.
    let tail = MemoryCheckpoint { memory: "я".repeat(memory_budget(full.len() - 1) / 2 + 1), through: 25 };
    assert_eq!(ready_prompt(&entries, &tail, full.len() - 1, false, &plain),
        Some(answer_prompt(&entries, &tail.memory, 25, usize::MAX, &plain).unwrap()));
    assert_eq!(ready_prompt(&[], &none, 5000, false, &plain), None);
    assert_eq!((memory_budget(52_428), memory_budget(8192)), (12_000, 2048));
    let question = [entry(0, "Вопрос")];
    assert_eq!(fixed_len(&prep(), 1) + history_len(&question, 0),
        answer_prompt(&question, "", 0, usize::MAX, &prep()).unwrap().len());
}
```

- [ ] **Шаг 3: Обновить ожидания о снимках.**
  - `screenshot.rs`, тест `the_request_tells_the_model_which_messages_are_pictures`: `attached.contains("это реплики #4, #6, #9 в истории")` и `single.contains("это реплики #4 в истории")`.
  - `lib.rs:1660`: `note.contains("реплики #2, #3, #4 в истории")`. `lib.rs:1669`: `note.contains("реплики #2, #4 в истории")`.
  - Остальные проверки этих тестов не меняются.

- [ ] **Шаг 4: Запустить тесты и убедиться, что новые падают.** Rust-команда из общих требований. Ожидаемо: ошибки сборки, нет `blocks`, `history_in`, `ready_prompt` и других.

- [ ] **Шаг 5: Создать `blocks.rs` и перевести на него `markdown_in`.** Вывод `markdown_in` не меняется ни на байт: тесты `rooms.rs` (`exported_history` и пять тестов блоков, `rooms.rs:900-978`) проходят без правок.

- [ ] **Шаг 6: Перестроить запрос в `context.rs` и заметку в `screenshot.rs`.** `prepare_with` после прежних проверок пробует `ready_prompt`. Дальше всё как сейчас: проверка `PREP_TOO_LARGE`, сброс слишком большой памяти, сжатие.

- [ ] **Шаг 7: Запустить все тесты Rust и убедиться, что всё проходит.**

---

### Задача 2: Части сжатия и отдельный цикл сжатия

**Файлы:**
- Изменить: `src-tauri/src/context.rs` — `ContextPlan::next_chunk` (`197-300`), новая `compress_with`, `prepare_with` (`24-124`).
- Тесты: `mod tests` и `mod stress_tests` в `context.rs`.

**Связи:**
- Берёт из задачи 1: `Blocks`, `source_label`, `SOURCES`, `KEEP_LAST`, `memory_budget`, `ready_prompt`.
- Даёт задачам 6 и 7:

```rust
pub async fn compress_with<G, F, C, X>(entries: Vec<TranscriptEntry>, checkpoint: MemoryCheckpoint, target: usize,
    budget: usize, generate: G, commit: C, cancelled: X) -> Result<MemoryCheckpoint, String>
where G: FnMut(SummaryChunk) -> F, F: Future<Output = Result<String, String>>,
      C: FnMut(MemoryCheckpoint) -> Result<(), String>, X: Fn() -> bool
```

**`compress_with`:**
- Сжимает историю частями `ContextPlan`, пока память не покроет первые `target` реплик. Бюджет памяти — `memory_budget(budget)`.
- Если `checkpoint.memory` длиннее `memory_budget(budget)`, начинает с пустой памяти и реплики 0.
- После каждой части, которая кончается на целой реплике, вызывает `commit`.
- Возвращает последнюю сохранённую точку. Если сжимать нечего (`target <= through`), сразу возвращает точку, без запросов.
- `cancelled` проверяется перед каждой частью, после ответа модели и перед `commit`. При отмене — `Err("Запрос отменён")`.
- В `prepare_with` внутри внешнего `loop` создание `ContextPlan` и цикл его частей (`context.rs:91-111`) заменяются одним вызовом `compress_with(entries.clone(), MemoryCheckpoint { memory, through }, target, budget, &mut generate, &mut commit, &cancelled)`. Остальное в `prepare_with` не меняется.

**Части сжатия:**
- В задачу части после «…не более {N} байт UTF-8.» через пробел добавляется `SOURCES`.
- Заголовок целой реплики — `\n[#{номер} · {источник} · {когда}]\n`, затем текст и `\n`.
- Заголовок куска — `\n[#{номер} · {источник} · {когда} · часть с байта {начало} из {всего}]\n`. Он ставится, когда кусок начинается не с нуля или реплика не помещается целиком.
- `{когда}` — как в задаче 1, по своему `Blocks::new(&chrono::Local)` на каждую часть: первая реплика части идёт с датой. Склеивания нет, заголовок у каждой реплики.
- Остальной разбор не меняется: пределы, разрез по границе знака, тексты ошибок.

- [ ] **Шаг 1: Написать падающий тест в `mod tests`.**

```rust
#[test]
fn a_compression_part_names_every_entry_and_the_piece_of_a_long_one() {
    let text = "А🙂界".repeat(3000); // 27 000 байт
    let mut plan = ContextPlan::new(vec![entry(0, "Раньше"), entry(1, &text)], String::new(), 0, 2, 2400, 200).unwrap();
    let first = plan.next_chunk().unwrap().unwrap();
    assert!(first.prompt.contains("\n[#0 · Заметка · 2026-11-16]\nРаньше\n"), "{}", first.prompt);
    assert!(first.prompt.contains("Источники реплик: «Микрофон» — сам пользователь"));
    assert_eq!((first.to_entry, first.to_byte), (1, 0));
    plan.accept_summary(first.id, "Память").unwrap();
    let second = plan.next_chunk().unwrap().unwrap();
    assert!(second.prompt.contains("\n[#1 · Заметка · 2026-11-16 · часть с байта 0 из 27000]\n"), "{}", second.prompt);
    plan.accept_summary(second.id, "Память").unwrap();
    let third = plan.next_chunk().unwrap().unwrap();
    assert!(third.prompt.contains(&format!("\n[#1 · Заметка · 2026-11-16 · часть с байта {} из 27000]\n", second.to_byte)));
}
```

- [ ] **Шаг 2: Перевести `mod stress_tests` на новые заголовки.**
  - `Receipt::piece(&mut self, index: usize, offset: usize, total: usize, text: &str)`. В начале реплики хеширует только номер; `id`, источник и время больше не участвуют. `prefixes` — так же.
  - `receipt_summary` разбирает заголовки `\n[#…]\n`. Поля разделены ` · `. Первое — номер. Если полей четыре, четвёртое «часть с байта X из Y» даёт начало и длину; иначе начало 0, а длина — длина текста. Текст кончается перед следующим `\n[#` или в конце части; последний `\n` отбрасывается.
  - Тест `compression_never_sees_the_preparation_and_the_final_prompt_does` дополнить. Реплики — `TranscriptEntry { id: format!("ID-МЕТКА-{i}"), translation: Some("ПЕРЕВОД-МЕТКА".into()), ..entry(i, …) }`. В частях по-прежнему нет «МЕТКА». В итоговом запросе есть три метки подготовки, но нет `ID-МЕТКА` и `ПЕРЕВОД-МЕТКА`.
  - Новый тест:

```rust
#[tokio::test]
async fn a_compression_alone_stops_at_its_target_and_rebuilds_an_oversized_memory() {
    let entries: Vec<_> = (0..120).map(|i| entry(i, format!("{i}: {}", "факты🙂".repeat(40)))).collect();
    let expected = prefixes(&entries);
    let saved = RefCell::new(Vec::new());
    let done = compress_with(entries.clone(), MemoryCheckpoint { memory: String::new(), through: 0 }, 100, 8192,
        |chunk| { assert!(chunk.to_entry <= 100 && chunk.prompt.len() <= 8192); ready(Ok(receipt_summary(&chunk))) },
        |checkpoint| { assert_checkpoint(&checkpoint, &expected); saved.borrow_mut().push(checkpoint.through); Ok(()) },
        || false).await.unwrap();
    assert_eq!(done.through, 100);
    assert_checkpoint(&done, &expected);
    assert_eq!(saved.borrow().last(), Some(&100));
    // Nothing left to compress: no request at all.
    let calls = Cell::new(0);
    let same = compress_with(entries.clone(), done.clone(), 100, 8192,
        |chunk| { calls.set(calls.get() + 1); ready(Ok(receipt_summary(&chunk))) }, |_| Ok(()), || false).await.unwrap();
    assert_eq!((same, calls.get()), (done, 0));
    // A memory too big for this budget: the compression starts again from the first entry.
    let big = MemoryCheckpoint { memory: format!("{}{}", serde_json::to_string(&expected[90]).unwrap(), " ".repeat(12000)), through: 90 };
    let first = Cell::new(true);
    let rebuilt = compress_with(entries, big, 100, 8192,
        |chunk| { if first.replace(false) { assert_eq!((chunk.from_entry, chunk.from_byte), (0, 0)); } ready(Ok(receipt_summary(&chunk))) },
        |_| Ok(()), || false).await.unwrap();
    assert_eq!(rebuilt.through, 100);
}
```

- [ ] **Шаг 3: Запустить тесты и убедиться, что новые падают.**

- [ ] **Шаг 4: Перестроить `next_chunk`.**

- [ ] **Шаг 5: Выделить `compress_with` и перевести на неё `prepare_with`.** В `prepare_with` число 8 заменить на `KEEP_LAST`.

- [ ] **Шаг 6: Запустить все тесты Rust и убедиться, что всё проходит.** Прежние тесты сжатия проходят без других правок, в том числе `thousands_of_entries_use_real_prompt_prefixes_and_keep_complete_tail`: каждый байт истории попадает в сжатие ровно один раз.

---

### Задача 3: Настоящее окно модели Claude

**Файлы:**
- Изменить: `src-tauri/src/providers/claude.rs` — `Reply` (`811-1027`), `Claude` (`14-21`, `431-441`), `refresh_checked` (`573-607`), `request` (`683-798`).
- Изменить: `src-tauri/src/providers.rs` — `Providers::settled_catalog`.
- Изменить: `src-tauri/src/lib.rs` — `take_windows`, `Backend::learn_windows`, вызовы в `begin_generation` и `spawn_translation`.
- Тесты: `mod tests` в `claude.rs`, `close_tests` в `lib.rs`.

**Связи:**
- Даёт задаче 5: поле `windows`, `save_windows`, `apply_windows`, `learn_window`.
- Даёт задаче 7: `Providers::settled_catalog`, `Backend::learn_windows`.

**Как устроено:**
- `fn reported_window(result: &Value, model: &str) -> Option<usize>` — в `result["modelUsage"]` берётся запись с ключом `model`. Если её нет — запись, ключ которой совпадает с `model`, когда у обоих убрано `[1m]`. Из записи берётся `contextWindow`, только целое от 1 до 2 000 000.
- `Reply` запоминает окно из сообщения `result` по модели ответа. `finish` возвращает `(String, String, Value, Option<usize>)`: текст, модель, расход, окно.
- `#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)] struct LearnedWindow { window: usize, model: String }` — окно и модель, которая его сообщила.
- Новые поля `Claude`:
  - `windows: std::collections::BTreeMap<String, LearnedWindow>` — ключ — id модели из каталога: `sonnet`, `default` или полное имя;
  - `windows_file: PathBuf` = `work_dir.with_file_name("claude-windows.json")`.
- `Claude::new` читает файл. В файле объект JSON `{"<id>": {"window": N, "model": "<модель>"}}`. Запись с неверным id или моделью (`valid_model`) или с окном вне 1..=2 000 000 отбрасывается. Нечитаемый файл — пустой список.
- `fn save_windows(&self)` — запись во временный файл с уникальным именем рядом (`claude-windows.json.{случайное число}.tmp`) и переименование. Уникальное имя нужно потому, что с задачи 5 файл могут писать двое сразу: клиент и его копия. Ошибки записи пропускаются молча: окно узнается снова при следующем ответе.
- `fn learn_window(&mut self, id: &str, window: usize, model: &str)` — запоминает окно; если запись изменилась, пишет файл; затем `apply_windows`.
- `fn apply_windows(&mut self)` — каждой модели каталога ставит `context_window`. Это запомненное окно, если у её id нет записи в `resolved_models` или эта запись без `[1m]` равна запомненной модели без `[1m]` (так же сравнивает `Reply::check_model`). Иначе `None`: псевдоним теперь ведёт к другой модели.
- Запомненные окна не стираются при смене аккаунта. Окно модели без записи в `resolved_models` применяется как есть. Риск принят: бюджет и так считает байт за токен, а окно переписывается после каждого успешного запроса.
- `refresh_checked` вызывает `apply_windows` сразу после `update_catalog`.
- `request` после успешного запроса, в котором пришло окно, вызывает `learn_window(&selected, window, &answer.model)`. Так окно узнаётся у ответа, у перевода (под id модели перевода), а с задачи 4 — и у сжатия.
- `pub async fn settled_catalog(&self, provider: ProviderId) -> Result<Catalog, String>` в `Providers` — дожидается клиента (`lock().await`) и отдаёт копию каталога. При закрытых подключениях — ошибка `ensure_open`.
- `lib.rs`:
  - `fn take_windows(state: &mut ProviderState, catalog: &Catalog)` — переносит `context_window` моделей с тем же id. Остальное на карточке не трогает.
  - `impl Backend { async fn learn_windows(&self, provider: ProviderId) }` — только для Claude: `settled_catalog` и `take_windows` на карточку Claude. Окно не уведомляет: это делает вызывающий своим `emit`.
  - Вызовы: в `begin_generation` после успешного ответа, до `drop(turn)`; в `spawn_translation` после успешного перевода, до `drop(gate)`.

- [ ] **Шаг 1: Написать падающие тесты в `claude.rs`.**

```rust
#[test]
fn the_window_comes_from_the_usage_of_the_model_that_answered() {
    let with = |usage: Value| json!({"type": "result", "modelUsage": usage});
    let both = with(json!({"claude-haiku-test": {"contextWindow": 100}, "claude-sonnet-test": {"contextWindow": 200000}}));
    assert_eq!(reported_window(&both, "claude-sonnet-test"), Some(200_000));
    assert_eq!(reported_window(&with(json!({"claude-sonnet-test": {"contextWindow": 1000000}})), "claude-sonnet-test[1m]"), Some(1_000_000));
    for bad in [json!(0), json!(2_000_001), json!("200000"), json!(-1), json!(1.5)] {
        assert_eq!(reported_window(&with(json!({"claude-sonnet-test": {"contextWindow": bad}})), "claude-sonnet-test"), None);
    }
    assert_eq!(reported_window(&with(json!({"claude-opus-test": {"contextWindow": 200000}})), "claude-sonnet-test"), None);
    assert_eq!(reported_window(&json!({"type": "result"}), "claude-sonnet-test"), None);
    let mut reply = parser();
    reply.push(&init()).unwrap();
    reply.push(&delta("Ответ")).unwrap();
    let mut done = result("Ответ");
    done["modelUsage"] = json!({"claude-sonnet-test": {"contextWindow": 200000}});
    reply.push(&done).unwrap();
    assert_eq!(reply.finish().unwrap().3, Some(200_000));
}
#[test]
fn a_remembered_window_applies_only_to_the_model_it_was_learned_from() {
    let folder = std::env::temp_dir().join(format!("claude-windows-{:032x}", rand::random::<u128>()));
    std::fs::create_dir_all(&folder).unwrap();
    let window = |cli: &Claude, id: &str| cli.catalog.models.iter().find(|m| m.id == id).unwrap().context_window;
    let mut cli = Claude::new(PathBuf::from("unused"), folder.join("work"));
    cli.catalog.models = fallback_models();
    cli.resolved_models.insert("opus".into(), "claude-opus-new".into());
    cli.learn_window("sonnet", 200_000, "claude-sonnet-test");
    cli.learn_window("opus", 1_000_000, "claude-opus-old[1m]");
    assert_eq!([window(&cli, "sonnet"), window(&cli, "opus"), window(&cli, "haiku")], [Some(200_000), None, None]);
    // After a restart the windows come back; a broken record is dropped.
    let file = folder.join("claude-windows.json");
    let mut saved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    saved["haiku"] = json!({"window": 0, "model": "claude-haiku-test"});
    std::fs::write(&file, saved.to_string()).unwrap();
    let mut again = Claude::new(PathBuf::from("unused"), folder.join("work"));
    again.catalog.models = fallback_models();
    again.resolved_models.insert("opus".into(), "claude-opus-old".into());
    again.apply_windows();
    assert_eq!([window(&again, "sonnet"), window(&again, "opus"), window(&again, "haiku")], [Some(200_000), Some(1_000_000), None]);
    let _ = std::fs::remove_dir_all(&folder);
}
```

- [ ] **Шаг 2: Написать падающий тест в `close_tests` файла `lib.rs`.**

```rust
#[test]
fn a_learned_window_changes_only_the_window_on_the_card() {
    let model = |id: &str, name: &str| UiModel { id: id.into(), name: name.into(), context_window: None };
    let mut card = ProviderState { connected: true, budget_confirmed: true, selected_model: Some("sonnet".into()),
        status: "Моделей: 2 · готово".into(), models: vec![model("sonnet", "Sonnet"), model("opus", "Opus")], ..Default::default() };
    let catalog = Catalog { models: vec![providers::ModelOption { id: "sonnet".into(), name: "Другое имя".into(), context_window: Some(200_000) }], ..Default::default() };
    take_windows(&mut card, &catalog);
    assert_eq!(card.models.iter().map(|m| m.context_window).collect::<Vec<_>>(), [Some(200_000), None]);
    assert_eq!((card.models[0].name.as_str(), card.connected, card.budget_confirmed, card.selected_model.as_deref(), card.status.as_str()),
        ("Sonnet", true, true, Some("sonnet"), "Моделей: 2 · готово"));
}
```

- [ ] **Шаг 3: Запустить тесты и убедиться, что новые падают.**

- [ ] **Шаг 4: Добавить окна в `claude.rs`.**

- [ ] **Шаг 5: Добавить `settled_catalog`, `take_windows`, `learn_windows` и их вызовы.**

- [ ] **Шаг 6: Запустить все тесты Rust и убедиться, что всё проходит.**

---

### Задача 4: Сжатие без размышления у Claude и запрос сжатия у Claude и ChatGPT

**Файлы:**
- Изменить: `src-tauri/src/providers/claude.rs` — `isolated_settings` (`23-30`), `command` (`84-97`), `print_command` (`99-125`), `request`, новый `compress`.
- Изменить: `src-tauri/src/providers/chatgpt.rs` — новый `compress` рядом с `translate` (`236-247`).
- Тесты: `mod tests` в `claude.rs` и `chatgpt.rs`.

**Связи:**
- Берёт из задачи 3: `learn_window` внутри `request`.
- Даёт задаче 5:
  - `pub async fn compress(&mut self, prompt: &str, cancel: &AtomicBool, closed: &AtomicBool) -> Result<String, String>` у `Claude` — `request` с моделью для ответов, `SYSTEM_PROMPT`, без снимков, без размышления.
  - `pub async fn compress(&mut self, http: &reqwest::Client, prompt: &str, cancel: &AtomicBool, closed: &AtomicBool) -> Result<String, String>` у `ChatGpt` — `request` с моделью для ответов, `ANSWER_INSTRUCTIONS`, без снимков.

**Подписи:**
- `fn isolated_settings(think: bool) -> String`. При `think == false` в JSON добавляется `"alwaysThinkingEnabled": false`. При `true` JSON прежний.
- `fn command(executable: &Path, work_dir: &Path, think: bool) -> Command`. Все прежние вызовы (`auth status`, вход, каталог) передают `true`.
- `fn print_command(executable: &Path, work_dir: &Path, system_prompt: &str, think: bool) -> Command`.
- `request` получает последним параметром `think: bool`. `answer` и `translate` передают `true`, `compress` — `false`. Ответ и перевод не меняются.
- У ChatGPT и Antigravity размышление не трогаем.

- [ ] **Шаг 1: Написать падающие тесты в `claude.rs`.**
  - `the_print_command_carries_the_given_system_prompt`: вызов с `true`; значение после `--settings` не содержит `alwaysThinkingEnabled`. Тот же вызов с `false`: значение содержит `"alwaysThinkingEnabled":false`.
  - Новый тест:

```rust
#[test]
fn only_compression_turns_thinking_off() {
    let off: Value = serde_json::from_str(&isolated_settings(false)).unwrap();
    let on: Value = serde_json::from_str(&isolated_settings(true)).unwrap();
    assert_eq!(off["alwaysThinkingEnabled"], json!(false));
    assert!(on.get("alwaysThinkingEnabled").is_none());
    let mut rest = off.clone();
    rest.as_object_mut().unwrap().remove("alwaysThinkingEnabled");
    assert_eq!(rest, on);
}
```

  - Новый тест на поддельной программе, по образцу `an_answer_refused_for_an_expired_login_names_it_and_disconnects` (`claude.rs:1333-1368`). Константу `AUTH` из того теста вынести на уровень `mod tests` (с `#[cfg(unix)]`): её берут три теста на поддельной программе.

```rust
#[cfg(unix)]
#[tokio::test]
async fn a_compression_asks_without_thinking_and_the_window_is_remembered() {
    use std::os::unix::fs::PermissionsExt;
    // Claude Code that writes the arguments of every request next to itself and reports the window of its model.
    let script = r##"#!/bin/sh
case " $* " in
  *" --help "*) echo "--safe-mode --restricted --tools --strict-mcp-config --no-session-persistence --include-partial-messages" ;;
  *" status "*) echo 'AUTH' ;;
  *" --print "*) echo "$*" >> "$(dirname "$0")/calls.txt"; cat >/dev/null; cat <<'EOF'
{"type":"system","subtype":"init","session_id":"s","model":"claude-sonnet-test","apiKeySource":"none","permissionMode":"dontAsk","tools":[],"mcp_servers":[],"plugins":[]}
{"type":"result","subtype":"success","is_error":false,"num_turns":1,"session_id":"s","result":"Готово","usage":{"input_tokens":7,"output_tokens":1},"modelUsage":{"claude-sonnet-test":{"contextWindow":200000}}}
EOF
  ;;
esac
"##.replace("AUTH", AUTH);
    let folder = std::env::temp_dir().join(format!("claude-thinking-{:032x}", rand::random::<u128>()));
    std::fs::create_dir_all(&folder).unwrap();
    let fake = folder.join("claude");
    std::fs::write(&fake, script).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let no = AtomicBool::new(false);
    let mut cli = Claude::new(fake.clone(), folder.join("work"));
    cli.bind_identity(parse_auth(AUTH.as_bytes()).unwrap());
    cli.catalog.models = fallback_models();
    cli.catalog.selected = Some("sonnet".into());
    cli.catalog.budget_confirmed = true;
    assert_eq!(cli.answer("Вопрос", &[], Arc::new(|_| {}), &no, &no).await.unwrap().text, "Готово");
    assert_eq!(cli.compress("Сожми", &no, &no).await.unwrap(), "Готово");
    let calls = std::fs::read_to_string(folder.join("calls.txt")).unwrap();
    let calls: Vec<&str> = calls.lines().collect();
    assert_eq!(calls.len(), 2);
    assert!(!calls[0].contains("alwaysThinkingEnabled"), "ответ — как раньше");
    assert!(calls[1].contains("\"alwaysThinkingEnabled\":false") && calls[1].contains("--model sonnet"), "сжатие — без размышления");
    let window = |cli: &Claude| cli.catalog.models.iter().find(|m| m.id == "sonnet").unwrap().context_window;
    assert_eq!(window(&cli), Some(200_000));
    let mut again = Claude::new(fake, folder.join("work"));
    again.catalog.models = fallback_models();
    again.apply_windows();
    assert_eq!(window(&again), Some(200_000), "окно пережило перезапуск");
    let _ = std::fs::remove_dir_all(&folder);
}
```

- [ ] **Шаг 2: Написать падающий тест в `chatgpt.rs`.**

```rust
#[tokio::test]
async fn a_compression_passes_the_checks_of_an_answer() {
    let mut account = signed_in_account();
    account.catalog.budget_confirmed = false;
    let refused = account.compress(&reqwest::Client::new(), "Сожми", &AtomicBool::new(false), &AtomicBool::new(false)).await;
    assert_eq!(refused.unwrap_err(), "Подтверди ограничение расходов ChatGPT");
}
```

- [ ] **Шаг 3: Запустить тесты и убедиться, что новые падают.** Тест `#[cfg(unix)]` под Windows не собирается: его проверяет прогон Linux в шаге 6.

- [ ] **Шаг 4: Протянуть `think` и добавить `compress` в `claude.rs`.**

- [ ] **Шаг 5: Добавить `compress` в `chatgpt.rs`.**

- [ ] **Шаг 6: Запустить тесты Rust под Windows и прогон Linux в WSL.** Всё проходит, в том числе `a_compression_asks_without_thinking_and_the_window_is_remembered`.

---

### Задача 5: Второй одновременный запрос к Claude и ChatGPT

**Файлы:**
- Изменить: `src-tauri/src/providers/claude.rs`, `src-tauri/src/providers/chatgpt.rs` — `Clone`, `detach`, `take_back`.
- Изменить: `src-tauri/src/providers.rs` — `lock_unless_cancelled`, `Providers::compress`; `answer` и `translate` у Claude и ChatGPT ждут клиента.
- Тесты: `mod tests` в `claude.rs`, `chatgpt.rs` и `providers.rs`.

**Связи:**
- Берёт из задачи 3: `windows`, `save_windows`, `apply_windows`, `learn_window`. Из задачи 4: `Claude::compress`, `ChatGpt::compress`.
- Даёт задаче 7: `pub async fn compress(&self, provider: ProviderId, prompt: &str, cancel: Arc<AtomicBool>) -> Result<String, String>` у `Providers`.

**Как устроено.** Замысел оставил способ исполнителю; план выбирает копию клиента.
- Сжатие у Claude и ChatGPT идёт на копии клиента. Замок клиента берётся дважды на мгновение: снять копию и вернуть последствия запроса. Сам запрос идёт без замка. Поэтому перевод и ответ ждут сжатие лишь эти мгновения.
- Ответ и перевод у Claude и ChatGPT больше не отказывают сразу, когда клиент занят. Они ждут его, пока их не отменили. Двоих сразу по-прежнему не пускает затвор `Turns`. Команды подключения остаются на `try_lock`: перед ними `Turns::hold` дожидается конца сжатия (задача 7).
- Очередь замка tokio честная. Если сжатие получило отказ, возврат его последствий встаёт в очередь раньше следующего ответа или перевода, и тот уже видит снятое подтверждение.
- Antigravity не меняется: один запрос за раз, `try_lock`.

**Подписи:**
- `#[derive(Clone)]` у `Claude` и `ChatGpt`.
- `pub fn detach(&self) -> (Claude, Option<String>)` — копия и вход, при котором она снята.
- `pub fn take_back(&mut self, copy: Claude, identity_then: Option<String>)`:
  1. окна копии переносятся в клиент (запись копии заменяет прежнюю с тем же id), затем `save_windows` и `apply_windows`. Это делается всегда;
  2. если вход клиента уже не `identity_then` (пока шло сжатие, вышли или вошли заново), больше ничего не меняется;
  3. иначе, если вход копии отличается от `identity_then`, клиент получает `bind_identity(вход копии)`;
  4. иначе, если у копии снято `budget_confirmed`, оно снимается и у клиента.
- `pub fn detach(&self) -> (ChatGpt, Option<String>)` — копия и токен.
- `pub fn take_back(&mut self, copy: ChatGpt, token_then: Option<String>)` — если у копии токена нет, а у клиента всё ещё `token_then`, то `clear_credentials()`.
- `async fn lock_unless_cancelled<'a, T>(mutex: &'a Mutex<T>, cancel: &AtomicBool, closed: &AtomicBool) -> Result<tokio::sync::MutexGuard<'a, T>, String>` — `tokio::select!` между `mutex.lock()` и `cancelled(cancel, closed)`. При отмене — `Err("Запрос отменён")`.
- `Providers::compress`:
  - Claude: замок клиента через `lock_unless_cancelled`; под ним те же проверки, что у ответа (`providers.rs:190-194`), и `detach`. Затем `copy.compress(…)` без замка. Затем `self.claude.lock().await.take_back(copy, identity_then)`: последствия возвращаются всегда, даже после отмены. Возвращается результат запроса.
  - ChatGPT: то же, с `validate_prompt` и `ChatGpt::compress`.
  - Antigravity: `try_lock` (занят — `busy()`), `dispose()`, `validate_prompt`, `answer(prompt, no_delta(), …)` и текст ответа.

- [ ] **Шаг 1: Написать падающие тесты в `claude.rs`.**

```rust
#[test]
fn a_refusal_of_the_copy_reaches_the_client_unless_the_login_changed() {
    let folder = std::env::temp_dir().join(format!("claude-copy-{:032x}", rand::random::<u128>()));
    std::fs::create_dir_all(&folder).unwrap();
    let ready = || {
        let mut cli = Claude::new(PathBuf::from("unused"), folder.join("work"));
        cli.bind_identity(Some("first".into()));
        cli.catalog.models = fallback_models();
        cli.catalog.selected = Some("sonnet".into());
        cli.catalog.budget_confirmed = true;
        cli
    };
    // Paid usage: the confirmation goes, the login stays.
    let mut cli = ready();
    let (mut copy, then) = cli.detach();
    copy.after_refusal(OVERAGE_ERROR);
    cli.take_back(copy, then);
    assert!(cli.catalog.connected && !cli.catalog.budget_confirmed);
    // An expired login: the card asks to sign in.
    let mut cli = ready();
    let (mut copy, then) = cli.detach();
    copy.after_refusal(LOGIN_EXPIRED);
    cli.take_back(copy, then);
    assert!(!cli.catalog.connected && cli.catalog.models.is_empty());
    // The person signed in again while the compression ran: the refusal belonged to the old login.
    let mut cli = ready();
    let (mut copy, then) = cli.detach();
    copy.after_refusal(OVERAGE_ERROR);
    cli.bind_identity(Some("second".into()));
    cli.catalog.budget_confirmed = true;
    cli.take_back(copy, then);
    assert!(cli.catalog.connected && cli.catalog.budget_confirmed);
    // A window learned by the copy always comes back.
    let mut cli = ready();
    let (mut copy, then) = cli.detach();
    copy.learn_window("sonnet", 200_000, "claude-sonnet-test");
    cli.take_back(copy, then);
    assert_eq!(cli.catalog.models.iter().find(|m| m.id == "sonnet").unwrap().context_window, Some(200_000));
    let _ = std::fs::remove_dir_all(&folder);
}
```

  - Тест на поддельной программе. Он в `claude.rs`, потому что оттуда видны закрытое поле `Providers::claude` и `bind_identity`. `AUTH` — как в задаче 4.

```rust
#[cfg(unix)]
#[tokio::test]
async fn a_compression_runs_beside_a_translation_and_its_refusal_reaches_the_next_request() {
    use std::os::unix::fs::PermissionsExt;
    // A request without thinking (a compression) works for two seconds and then reports paid usage; any other answers at once.
    let script = r##"#!/bin/sh
case " $* " in
  *" --help "*) echo "--safe-mode --restricted --tools --strict-mcp-config --no-session-persistence --include-partial-messages" ;;
  *" status "*) echo 'AUTH' ;;
  *alwaysThinkingEnabled*) cat >/dev/null; sleep 2; cat <<'EOF'
{"type":"system","subtype":"init","session_id":"s","model":"claude-sonnet-test","apiKeySource":"none","permissionMode":"dontAsk","tools":[],"mcp_servers":[],"plugins":[]}
{"type":"rate_limit_event","session_id":"s","rate_limit_info":{"isUsingOverage":true}}
EOF
  ;;
  *" --print "*) cat >/dev/null; cat <<'EOF'
{"type":"system","subtype":"init","session_id":"s","model":"claude-sonnet-test","apiKeySource":"none","permissionMode":"dontAsk","tools":[],"mcp_servers":[],"plugins":[]}
{"type":"result","subtype":"success","is_error":false,"num_turns":1,"session_id":"s","result":"Готово"}
EOF
  ;;
esac
"##.replace("AUTH", AUTH);
    let folder = std::env::temp_dir().join(format!("claude-beside-{:032x}", rand::random::<u128>()));
    std::fs::create_dir_all(&folder).unwrap();
    let fake = folder.join("claude");
    std::fs::write(&fake, script).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let providers = Arc::new(Providers::new(folder.join("registration"), folder.join("agy"), folder.join("agy-work"), fake).unwrap());
    {
        let mut cli = providers.claude.lock().await;
        cli.bind_identity(parse_auth(AUTH.as_bytes()).unwrap());
        cli.catalog.models = fallback_models();
        cli.catalog.selected = Some("sonnet".into());
        cli.catalog.budget_confirmed = true;
    }
    let never = || Arc::new(AtomicBool::new(false));
    let compressing = tokio::spawn({
        let providers = providers.clone();
        async move { providers.compress(ProviderId::Claude, "Сожми", Arc::new(AtomicBool::new(false))).await }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    let started = Instant::now();
    assert_eq!(providers.translate(ProviderId::Claude, None, "Переводи.", "Hello", never()).await.unwrap(), "Готово");
    assert!(started.elapsed() < Duration::from_millis(1200) && !compressing.is_finished(), "перевод не ждёт сжатия");
    assert_eq!(compressing.await.unwrap().unwrap_err(), OVERAGE_ERROR);
    assert!(!providers.claude.lock().await.catalog.budget_confirmed);
    assert_eq!(providers.translate(ProviderId::Claude, None, "Переводи.", "Hello", never()).await.unwrap_err(),
        "Войди в Claude Code и подтверди отключение дополнительного использования");
    assert_eq!(providers.compress(ProviderId::Claude, "Сожми", never()).await.unwrap_err(),
        "Войди в Claude Code и подтверди отключение дополнительного использования", "сжатие проходит те же проверки");
    let _ = std::fs::remove_dir_all(&folder);
}
```

- [ ] **Шаг 2: Написать падающие тесты в `chatgpt.rs` и `providers.rs`.**

```rust
// chatgpt.rs
#[test]
fn an_expired_token_found_by_the_copy_signs_the_client_out_unless_it_signed_in_again() {
    let mut account = signed_in_account();
    let (mut copy, then) = account.detach();
    copy.clear_credentials();
    account.take_back(copy, then);
    assert!(account.access_token.is_none() && !account.catalog.budget_confirmed);
    let mut account = signed_in_account();
    let (mut copy, then) = account.detach();
    copy.clear_credentials();
    account.access_token = Some("новый вход".into());
    account.take_back(copy, then);
    assert_eq!(account.access_token.as_deref(), Some("новый вход"));
}
```

```rust
// providers.rs
#[tokio::test]
async fn a_request_waits_for_a_busy_client_until_it_is_cancelled() {
    let providers = Providers::new(PathBuf::from("missing-test-registration"), PathBuf::from("missing-test-cli"),
        PathBuf::from("unused"), PathBuf::from("missing-test-claude")).unwrap();
    let held = providers.claude.lock().await;
    let cancel = Arc::new(AtomicBool::new(false));
    let waiting = providers.translate(ProviderId::Claude, None, "Переводи.", "Hello", cancel.clone());
    tokio::pin!(waiting);
    assert!(tokio::time::timeout(Duration::from_millis(100), &mut waiting).await.is_err(), "ждёт клиента, а не отказывает сразу");
    cancel.store(true, Ordering::Release);
    let stopped = tokio::time::timeout(Duration::from_secs(1), waiting).await.expect("отмена прекращает ожидание");
    assert_eq!(stopped.unwrap_err(), "Запрос отменён");
    drop(held);
}
```

- [ ] **Шаг 3: Запустить тесты и убедиться, что новые падают.**

- [ ] **Шаг 4: Добавить `Clone`, `detach` и `take_back` у обоих клиентов.**

- [ ] **Шаг 5: Добавить `lock_unless_cancelled` и `Providers::compress`; перевести `answer` и `translate` у Claude и ChatGPT на ожидание клиента.** Тест `busy_provider_rejects_model_changes_without_waiting` (Antigravity) проходит без правок.

- [ ] **Шаг 6: Запустить тесты Rust под Windows и прогон Linux в WSL.** Всё проходит.

---

### Задача 6: Решения фонового сжатия

**Файлы:**
- Создать: `src-tauri/src/compaction.rs`.
- Изменить: `src-tauri/src/lib.rs:1-11` — `mod compaction;`.
- Изменить: `src-tauri/src/translation.rs` — `Translator::waiting`.
- Изменить: `src-tauri/src/session.rs` — поле `compactor` и четыре метода.
- Тесты: `mod tests` в `compaction.rs`, `translation.rs` и `session.rs`.

**Связи:**
- Берёт из задачи 1: `history_len`, `entry_cost`, `fixed_len`, `memory_budget`, `KEEP_LAST`, `ready_prompt` (в тестах). Из задачи 2: `MemoryCheckpoint`. Из `screenshot.rs`: `MAX_PER_REQUEST`, `BUDGET_PER_PICTURE`. Из `translation.rs`: `RETRY_DELAY`, `is_transient`.
- Даёт задаче 7: `Compactor::{set_listening, set_button, cancel, pause, unpause}`; `Job` с открытыми полями; `RoomSession::{compactor, next_compaction, save_compaction, finish_compaction, compaction_view}`.

**Пороги.** Решение замысла; числа — в `compaction.rs`.
- `pub const MIN_FREE: usize = 4096;` — при меньшем свободном месте фоновое сжатие не идёт.
- `pub const SCREENSHOT_RESERVE: usize = MAX_PER_REQUEST * BUDGET_PER_PICTURE + 1000;` — три снимка и заметка о них.
- `pub fn free_space(prep: &RoomPrep, entries: usize, budget: usize) -> usize` — `budget` минус `fixed_len(prep, entries) + memory_budget(budget) + SCREENSHOT_RESERVE`, не меньше нуля.
- `pub fn target(entries: &[TranscriptEntry], memory: &MemoryCheckpoint, prep: &RoomPrep, budget: usize) -> Option<usize>` — сколько первых реплик должна покрыть память после сжатия, или `None`. По шагам:
  1. `through = memory.through`. Если `memory.memory.len() > memory_budget(budget)`, то `through = 0`: память пересоберётся с начала, как у кнопки.
  2. `free = free_space(prep, entries.len(), budget)`. При `free < MIN_FREE` — `None`.
  3. При `history_len(entries, through) * 5 < free * 3` (меньше 60%) — `None`.
  4. Дословный хвост: идти от последней реплики к `through` и складывать `entry_cost`, пока сумма не больше `free / 4`. `start` — первая реплика хвоста.
  5. `target = start.min(entries.len().saturating_sub(KEEP_LAST))`.
  6. При `target <= through` — `None`.
  7. При `history_len(entries, target) * 5 >= free * 3` — `None`. Такое сжатие не опустит историю ниже порога, поэтому его не начинают вовсе.

**`Compactor`** — по образцу `Translator`:

```rust
pub struct Job {
    pub provider: ProviderId,
    pub entries: Vec<TranscriptEntry>,
    /// The memory of the room when the job began; `compress_with` sets an oversized one aside.
    pub checkpoint: MemoryCheckpoint,
    pub target: usize,
    pub budget: usize,
    /// Raised by a change of room or connection, by an answer on Antigravity and by a refused save.
    pub cancel: Arc<AtomicBool>,
    serial: u64,
}
#[derive(Default)]
pub struct Compactor { listening: bool, running: Option<Running>, stopped: Option<String>, retried: bool, button: bool,
    paused: HashMap<ProviderId, usize>, generation: u64, serial: u64 }
struct Running { serial: u64, generation: u64, provider: ProviderId, cancel: Arc<AtomicBool>, room_id: String, expected: MemoryCheckpoint }
```

- `pub fn reset(&mut self)` — открылась другая комната или удалена открытая. Идущее задание отменяется, поколение +1, остановка и повтор снимаются.
- `pub fn set_listening(&mut self, listening: bool)` — включение снимает остановку и повтор. Выключение задание не отменяет: идущий запрос доработает и сохранится.
- `pub fn set_button(&mut self, button: bool)` — кнопка сжимает сама, новые задания не начинаются.
- `pub fn next_job(&mut self, room_id: &str, provider: ProviderId, entries: &[TranscriptEntry], memory: MemoryCheckpoint, prep: &RoomPrep, budget: usize) -> Option<Job>` — `None` без расшифровки, при идущем задании, после остановки, при `button`, на паузе этого сервиса и когда `target` — `None`. Иначе задание; его `expected` — переданная память.
- `pub fn may_save(&mut self, job: &Job, room_id: &str, memory_now: &MemoryCheckpoint, checkpoint: &MemoryCheckpoint) -> bool` — да, если это идущее задание текущего поколения, комната та же и память комнаты равна `expected`; тогда `expected = checkpoint`. Иначе поднимает `job.cancel` и отвечает нет.
- `pub fn finish(&mut self, job: &Job, result: Result<(), String>) -> Option<Duration>` — конец задания:
  - задание с чужим `serial` ничего не меняет;
  - своё задание всегда снимается с `running`, даже из прежнего поколения: иначе новое так и не начнётся. Для прежнего поколения на этом всё;
  - успех снимает повтор;
  - ошибка при поднятом `job.cancel` — не отказ, больше ничего не меняет;
  - первый временный сбой (`is_transient`) — `Some(RETRY_DELAY)`;
  - иначе остановка с причиной `format!("Сжатие заранее остановлено: {error}")`.
- `pub fn cancel(&mut self, provider: ProviderId)` — отменить идущее задание этого сервиса. Так ответ у Antigravity забирает сервис.
- `pub fn pause(&mut self, provider: ProviderId)` и `pub fn unpause(&mut self, provider: ProviderId)` — смена подключения. `pause` отменяет идущее задание этого сервиса, и новые для него не начинаются до `unpause`. Счётчик на сервис, как `Translator::pause`.
- `pub fn view(&self) -> Option<String>` — «Сжимаю начало разговора заранее…», пока идёт задание текущего поколения; иначе причина остановки; иначе `None`.

**`RoomSession` и переводчик:**
- Поле `pub compactor: Compactor`. `activate` и удаление открытой комнаты в `trash` вызывают `compactor.reset()`.
- `pub fn next_compaction(&mut self, provider: ProviderId, budget: usize) -> Option<Job>` — без открытой комнаты нет. У Antigravity нет, пока `translator.waiting()`. Иначе `compactor.next_job` с живыми репликами (`conversation.entries()`), памятью и подготовкой комнаты.
- `pub fn save_compaction(&mut self, job: &Job, checkpoint: MemoryCheckpoint) -> Result<(), String>` — `may_save` с id открытой комнаты (без комнаты — пустая строка) и её памятью. Отказ — `Err("Запрос отменён")`. Иначе `set_memory`.
- `pub fn finish_compaction(&mut self, job: &Job, result: Result<(), String>) -> Option<Duration>` и `pub fn compaction_view(&self) -> Option<String>` (без комнаты — `None`).
- `pub fn waiting(&self) -> bool` у `Translator` — идёт запрос перевода, в живой очереди есть фразы или нажата «Перевести».

- [ ] **Шаг 1: Написать падающие тесты порогов в `compaction.rs`.**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::{answer_prompt, entry_cost, history_len, memory_budget, ready_prompt, KEEP_LAST};
    const BUDGET: usize = 52_428;
    /// `bytes` letters, ten seconds after the previous entry. The sources take turns, so each entry is a block.
    fn said(index: usize, bytes: usize) -> TranscriptEntry {
        let at = chrono::DateTime::parse_from_rfc3339("2026-12-08T10:00:00Z").unwrap() + chrono::Duration::seconds(index as i64 * 10);
        TranscriptEntry { id: index.to_string(), source: if index % 2 == 0 { "microphone" } else { "system" }.into(),
            text: "a".repeat(bytes), at: at.to_rfc3339(), ..Default::default() }
    }
    fn none() -> MemoryCheckpoint { MemoryCheckpoint { memory: String::new(), through: 0 } }

    #[test]
    fn a_compression_starts_at_sixty_percent_and_keeps_a_quarter_verbatim() {
        let prep = RoomPrep::default();
        let mut entries = Vec::new();
        let at = loop {
            entries.push(said(entries.len(), 150));
            let (free, unsent) = (free_space(&prep, entries.len(), BUDGET), history_len(&entries, 0));
            match target(&entries, &none(), &prep, BUDGET) {
                None => assert!(unsent * 5 < free * 3, "{unsent} из {free}"),
                Some(at) => { assert!(unsent * 5 >= free * 3); break at; }
            }
        };
        let free = free_space(&prep, entries.len(), BUDGET);
        let tail: usize = (at..entries.len()).map(|index| entry_cost(&entries, index)).sum();
        assert!(tail <= free / 4 && tail + entry_cost(&entries, at - 1) > free / 4, "{tail} из {free}");
        assert!(at <= entries.len() - KEEP_LAST);
        let compressed = MemoryCheckpoint { memory: "Память".into(), through: at };
        assert_eq!(target(&entries, &compressed, &prep, BUDGET), None, "после сжатия новое не начинается");
    }
    #[test]
    fn the_answer_still_fits_while_a_compression_runs() {
        let prep = RoomPrep { context: "Резюме".repeat(200), ..Default::default() };
        // Room for an answer with three screenshots.
        let room = BUDGET - SCREENSHOT_RESERVE;
        // The background compression begins at sixty percent: the answer fits as it is.
        let mut entries = Vec::new();
        while target(&entries, &none(), &prep, BUDGET).is_none() { entries.push(said(entries.len(), 150)); }
        assert!(ready_prompt(&entries, &none(), room, false, &prep).is_some());
        // Later in the call: the oldest entries are in the largest memory allowed, the rest fill all the free space.
        let entries: Vec<_> = (0..400).map(|index| said(index, 150)).collect();
        let free = free_space(&prep, entries.len(), BUDGET);
        let through = (0..entries.len()).find(|&from| history_len(&entries, from) <= free).unwrap();
        let memory = MemoryCheckpoint { memory: "п".repeat(memory_budget(BUDGET) / 2), through };
        assert!(answer_prompt(&entries, "", 0, room, &prep).is_err(), "вся история уже не помещается");
        assert!(ready_prompt(&entries, &memory, room, false, &prep).is_some(), "память не отброшена ради снимков");
    }
    #[test]
    fn a_compression_that_cannot_get_below_the_threshold_never_starts() {
        let prep = RoomPrep::default();
        let free = free_space(&prep, 41, BUDGET);
        // A pasted document among the last eight entries: compressing everything before them would not help.
        let mut entries: Vec<_> = (0..40).map(|index| said(index, 150)).collect();
        entries.push(said(40, free * 3 / 5));
        assert!(history_len(&entries, 0) * 5 >= free * 3);
        assert_eq!(target(&entries, &none(), &prep, BUDGET), None);
        // Eight more entries: now the document goes into the memory, and the last eight stay as they are.
        entries.extend((41..49).map(|index| said(index, 150)));
        assert_eq!(target(&entries, &none(), &prep, BUDGET), Some(41));
    }
    #[test]
    fn a_memory_too_big_for_a_smaller_model_is_rebuilt_from_the_start() {
        let prep = RoomPrep::default();
        let entries: Vec<_> = (0..200).map(|index| said(index, 150)).collect();
        let big = MemoryCheckpoint { memory: "п".repeat(5_000), through: 190 }; // 10 000 байт
        assert!(target(&entries, &big, &prep, 32_000).is_some());
        assert_eq!(target(&entries, &big, &prep, 32_000), target(&entries, &none(), &prep, 32_000));
        assert_eq!(target(&entries, &big, &prep, BUDGET), None, "под большой бюджет память помещается, а после неё лишь 10 реплик");
    }
    #[test]
    fn no_compression_when_the_preparation_leaves_no_room() {
        let prep = RoomPrep { context: "я".repeat(8000), ..Default::default() };
        let entries: Vec<_> = (0..300).map(|index| said(index, 150)).collect();
        assert!(free_space(&prep, entries.len(), 40_000) < MIN_FREE);
        assert_eq!(target(&entries, &none(), &prep, 40_000), None);
    }
}
```

- [ ] **Шаг 2: Написать падающие тесты `Compactor`** в том же модуле.

```rust
const ROOM: &str = "0123456789abcdef0123456789abcdef";
const OTHER: &str = "fedcba9876543210fedcba9876543210";
fn listening() -> (Compactor, Vec<TranscriptEntry>) {
    let mut compactor = Compactor::default();
    compactor.set_listening(true);
    (compactor, (0..200).map(|index| said(index, 150)).collect())
}
fn job(compactor: &mut Compactor, entries: &[TranscriptEntry], provider: ProviderId) -> Option<Job> {
    compactor.next_job(ROOM, provider, entries, none(), &RoomPrep::default(), BUDGET)
}
fn memory(text: &str, through: usize) -> MemoryCheckpoint { MemoryCheckpoint { memory: text.into(), through } }

#[test]
fn a_compression_needs_listening_and_runs_one_at_a_time() {
    let (mut compactor, entries) = listening();
    assert!(job(&mut Compactor::default(), &entries, ProviderId::Claude).is_none(), "без расшифровки сжатие не начинается");
    let first = job(&mut compactor, &entries, ProviderId::Claude).expect("история перешла порог");
    assert_eq!(first.target, target(&entries, &none(), &RoomPrep::default(), BUDGET).unwrap());
    assert_eq!(compactor.view().as_deref(), Some("Сжимаю начало разговора заранее…"));
    assert!(job(&mut compactor, &entries, ProviderId::Claude).is_none(), "второе сжатие не начинается");
    assert_eq!(compactor.finish(&first, Ok(())), None);
    assert_eq!(compactor.view(), None);
    compactor.set_button(true);
    assert!(job(&mut compactor, &entries, ProviderId::Claude).is_none(), "кнопка сжимает сама");
    compactor.set_button(false);
    assert!(job(&mut compactor, &entries, ProviderId::Claude).is_some());
}
#[test]
fn a_refusal_stops_the_compression_until_listening_starts_again() {
    let (mut compactor, entries) = listening();
    let running = job(&mut compactor, &entries, ProviderId::Claude).unwrap();
    assert_eq!(compactor.finish(&running, Err("Достигнут лимит подписки".into())), None);
    let stopped = Some("Сжатие заранее остановлено: Достигнут лимит подписки".to_string());
    assert_eq!(compactor.view(), stopped);
    assert!(job(&mut compactor, &entries, ProviderId::Claude).is_none());
    compactor.set_listening(false);
    assert_eq!(compactor.view(), stopped, "надпись остаётся до нового включения расшифровки");
    compactor.set_listening(true);
    assert_eq!(compactor.view(), None);
    assert!(job(&mut compactor, &entries, ProviderId::Claude).is_some());
}
#[test]
fn a_network_failure_is_retried_once() {
    let (mut compactor, entries) = listening();
    let running = job(&mut compactor, &entries, ProviderId::Chatgpt).unwrap();
    assert_eq!(compactor.finish(&running, Err("Не удалось соединиться с ChatGPT".into())), Some(RETRY_DELAY));
    let again = job(&mut compactor, &entries, ProviderId::Chatgpt).unwrap();
    assert_eq!(compactor.finish(&again, Err("Не удалось соединиться с ChatGPT".into())), None);
    assert!(compactor.view().unwrap().starts_with("Сжатие заранее остановлено"));
}
#[test]
fn a_cancelled_compression_is_no_refusal() {
    let (mut compactor, entries) = listening();
    let running = job(&mut compactor, &entries, ProviderId::Antigravity).unwrap();
    compactor.cancel(ProviderId::Claude);
    assert!(!running.cancel.load(Ordering::Acquire), "отмена у другого сервиса его не трогает");
    compactor.cancel(ProviderId::Antigravity);
    assert!(running.cancel.load(Ordering::Acquire));
    assert_eq!(compactor.finish(&running, Err("Запрос отменён".into())), None);
    assert_eq!(compactor.view(), None);
    assert!(job(&mut compactor, &entries, ProviderId::Antigravity).is_some(), "сжатие продолжится позже");
}
#[test]
fn a_change_of_connection_holds_the_compression_until_it_ends() {
    let (mut compactor, entries) = listening();
    let running = job(&mut compactor, &entries, ProviderId::Claude).unwrap();
    compactor.pause(ProviderId::Claude);
    assert!(running.cancel.load(Ordering::Acquire));
    assert_eq!(compactor.finish(&running, Err("Запрос отменён".into())), None);
    assert!(job(&mut compactor, &entries, ProviderId::Claude).is_none(), "пока меняется подключение, сжатие не начинается");
    compactor.unpause(ProviderId::Claude);
    assert!(job(&mut compactor, &entries, ProviderId::Claude).is_some());
}
#[test]
fn a_summary_lands_only_over_the_memory_it_started_from() {
    let (mut compactor, entries) = listening();
    let running = job(&mut compactor, &entries, ProviderId::Claude).unwrap();
    assert!(compactor.may_save(&running, ROOM, &none(), &memory("Память 1", 50)));
    assert!(compactor.may_save(&running, ROOM, &memory("Память 1", 50), &memory("Память 2", 90)), "следующая часть ложится поверх своей");
    assert!(!compactor.may_save(&running, ROOM, &memory("Память кнопки", 120), &memory("Память 3", 130)), "более новую память не затирает");
    assert!(running.cancel.load(Ordering::Acquire), "отказ останавливает и запросы");
    compactor.finish(&running, Err("Запрос отменён".into()));
    let running = job(&mut compactor, &entries, ProviderId::Claude).unwrap();
    assert!(!compactor.may_save(&running, OTHER, &none(), &memory("Память 1", 50)), "в другую комнату не попадает");
}
#[test]
fn a_room_change_drops_the_running_compression_and_a_stop_of_listening_does_not() {
    let (mut compactor, entries) = listening();
    let running = job(&mut compactor, &entries, ProviderId::Claude).unwrap();
    compactor.set_listening(false);
    assert!(!running.cancel.load(Ordering::Acquire), "идущий запрос дорабатывает");
    assert!(compactor.may_save(&running, ROOM, &none(), &memory("Память 1", 50)));
    assert_eq!(compactor.finish(&running, Ok(())), None);
    assert!(job(&mut compactor, &entries, ProviderId::Claude).is_none(), "новые запросы не начинаются");
    compactor.set_listening(true);
    let running = job(&mut compactor, &entries, ProviderId::Claude).unwrap();
    compactor.reset();
    assert!(running.cancel.load(Ordering::Acquire));
    assert!(!compactor.may_save(&running, ROOM, &none(), &memory("Память 1", 50)));
    assert!(job(&mut compactor, &entries, ProviderId::Claude).is_none(), "старый запрос ещё идёт");
    assert_eq!(compactor.finish(&running, Ok(())), None);
    assert_eq!(compactor.view(), None);
    assert!(job(&mut compactor, &entries, ProviderId::Claude).is_some(), "конец старого задания освобождает место новому");
}
```

- [ ] **Шаг 3: Написать падающие тесты в `translation.rs` и `session.rs`.**

```rust
// translation.rs
#[test]
fn translation_waits_while_a_phrase_waits_or_a_request_runs() {
    let mut translator = Translator::default();
    let mut entries = [said(1, "Hello")];
    assert!(!translator.waiting());
    translator.phrase_added("1");
    assert!(translator.waiting());
    let batch = translator.next_batch(ROOM, ProviderId::Antigravity, &entries).unwrap();
    assert!(translator.waiting(), "запрос идёт");
    apply(&mut entries, &translator.finish(&batch, Outcome::Reply(r#"{"1":"Привет"}"#.into())));
    assert!(!translator.waiting());
    translator.request_missed();
    assert!(translator.waiting());
}
```

```rust
// session.rs
/// A room past the threshold of background compression under a 52 KB budget.
fn long_room(path: &std::path::Path) -> RoomSession {
    let mut session = RoomSession::new(RoomStore::open(path.to_path_buf()).unwrap());
    session.create().unwrap();
    for index in 0..200 { session.add_utterance("user", &format!("{index}: {}", "слово ".repeat(25)), Instant::now()).unwrap(); }
    session.compactor.set_listening(true);
    session
}
#[test]
fn a_compression_saves_only_into_its_own_room() {
    let path = std::env::temp_dir().join(format!("sobesednik-compaction-{:032x}", rand::random::<u128>()));
    let mut session = long_room(&path);
    let first = session.room.as_ref().unwrap().id.clone();
    let job = session.next_compaction(ProviderId::Claude, 52_428).expect("история перешла порог");
    session.save_compaction(&job, MemoryCheckpoint { memory: "Пересказ".into(), through: 50 }).unwrap();
    assert_eq!(session.room.as_ref().map(|room| (room.memory.as_str(), room.memory_through)), Some(("Пересказ", 50)));
    // Listening stops and another room opens while the compression still runs.
    session.compactor.set_listening(false);
    session.create().unwrap();
    assert!(job.cancel.load(Ordering::Acquire));
    assert_eq!(session.save_compaction(&job, MemoryCheckpoint { memory: "Пересказ 2".into(), through: 90 }).unwrap_err(), "Запрос отменён");
    assert!(session.room.as_ref().unwrap().memory.is_empty());
    assert_eq!(session.compaction_view(), None);
    session.open(&first).unwrap();
    assert_eq!(session.room.as_ref().unwrap().memory, "Пересказ");
    cleanup(path);
}
#[test]
fn an_antigravity_compression_waits_while_translation_waits() {
    let path = std::env::temp_dir().join(format!("sobesednik-compaction-{:032x}", rand::random::<u128>()));
    let mut session = long_room(&path);
    let room_id = session.room.as_ref().unwrap().id.clone();
    session.set_translate(&room_id, true).unwrap();
    session.add_speech("system", "Tell me about Omsk", "en", Instant::now()).unwrap();
    assert!(session.next_compaction(ProviderId::Antigravity, 52_428).is_none(), "у Antigravity перевод идёт первым");
    assert!(session.next_compaction(ProviderId::Claude, 52_428).is_some(), "у Claude сжатие идёт рядом с переводом");
    cleanup(path);
}
```

- [ ] **Шаг 4: Запустить тесты и убедиться, что новые падают.**

- [ ] **Шаг 5: Написать `compaction.rs`.**

- [ ] **Шаг 6: Добавить `Translator::waiting` и методы `RoomSession`.**

- [ ] **Шаг 7: Запустить все тесты Rust и убедиться, что всё проходит.**

---

### Задача 7: Связка в `lib.rs`

**Файлы:**
- Изменить: `src-tauri/src/core.rs:224-264` — поле `AppState.compaction`.
- Изменить: `src-tauri/src/lib.rs`:
  - `Turns` и `Hold` (`285-324`); новые `Lane` и `ButtonCompaction`;
  - новые `spawn_compaction`, `run_compaction`, `compaction_service`;
  - `begin_generation` (`625-706`), `prepare_context` (`733-760`);
  - `start_listening` (`469-595`), `sync_room` (`55-79`);
  - `translation_refused` (`133-136`), `show_translation_refusal` (`277-279`);
  - запуск цикла рядом с `spawn_translation` (`1436`).
- Тесты: `turn_tests` (`1539-1643`), `close_tests`.

**Связи:**
- Берёт: `context::{ready_prompt, compress_with, prepare_with, MemoryCheckpoint}` (задачи 1–2); `Providers::{compress, settled_catalog}`, `Backend::learn_windows` (задачи 3 и 5); `Compactor`, `Job` и методы `RoomSession` (задача 6).
- Даёт задаче 8: `pub compaction: Option<String>` в `AppState`. В JSON это `compaction`: строка или `null`. В `AppState::new` — `None`.

**Затворы и дорожки.**
- `struct Turns { session, gates: [Arc<tokio::sync::Mutex<()>>; 3], lanes: [Arc<tokio::sync::Mutex<()>>; 3], translate: Arc<tokio::sync::Notify>, compact: Arc<tokio::sync::Notify> }`. Затвор — кто сейчас говорит с сервисом: ответ, смена подключения или перевод. Дорожка — фоновое сжатие Claude или ChatGPT, одно на сервис.
- `fn wake(&self)` — будит оба цикла: `notify_one` у `translate` и у `compact`. Им заменяются `turns.wake.notify_one()` в `lib.rs:322, 406, 529`.
- `async fn hold(&self, provider: ProviderId) -> Hold` — смена подключения. Под одним замком сессии: пауза перевода и пауза сжатия (`compactor.pause(provider)`). Затем затвор, затем дорожка. `Hold` держит оба. При уходе отпускает дорожку и затвор, снимает обе паузы, вызывает `wake()`. Пауза сжатия нужна: пока `hold` ждёт затвор, кончившееся сжатие освобождает дорожку, и без паузы цикл тут же начал бы новое.
- `async fn hold_for_answer(&self, provider: ProviderId) -> Hold` — ответ и итог: пауза перевода; у Antigravity ещё `compactor.cancel(provider)`; только затвор. При уходе снимает паузу перевода и вызывает `wake()`.
- `fn try_compaction(&self, provider: ProviderId) -> Option<Lane>` — у Claude и ChatGPT свободная дорожка, у Antigravity свободный затвор. `Lane` при уходе вызывает `wake()`.
- `async fn await_compaction(&self, provider: ProviderId, stop: impl Fn() -> bool) -> Result<ButtonCompaction, String>`:
  - ставит `compactor.set_button(true)`;
  - у Claude и ChatGPT ждёт дорожку и каждые 25 мс проверяет `stop()`; при `stop()` снимает флажок и возвращает `Err("Запрос отменён")`;
  - у Antigravity ничего не ждёт: затвор уже у ответа, а фоновое сжатие отменил `hold_for_answer`;
  - `ButtonCompaction` держит дорожку. При уходе отпускает её, вызывает `set_button(false)` и `wake()`.
- Затвор всегда берётся раньше дорожки. Дорожку без затвора берёт только фоновое сжатие. Так ожидания не замыкаются в круг. `Hold` и `ButtonCompaction` при уходе берут замок сессии, поэтому их не отпускают под этим замком.

**Цикл фонового сжатия.**
- `fn compaction_service(view: &AppState) -> Option<(ProviderId, usize)>` — сервис для ответов и бюджет его модели. Проверки сервиса те же, что в `begin_generation:632-637`: не идёт вход и обновление, модель выбрана, у ChatGPT и Claude — подключено и подтверждено. Бюджет — тот же `providers::input_budget`. `view.busy`, комната и расшифровка здесь не проверяются: сжатие идёт и во время ответа, а о расшифровке знает `Compactor`.
- `fn spawn_compaction(this: Arc<Backend>, app: tauri::AppHandle)` — по образцу `spawn_translation`. Ждёт `turns.compact`. Затем в цикле:
  1. `compaction_service` (замок `view` отпускается сразу);
  2. `try_compaction`;
  3. `next_compaction` и `sync_room` под замком сессии, затем `emit`;
  4. `run_compaction`, затем `drop(lane)`;
  5. ошибка без поднятого `job.cancel` — `background_refused(job.provider).await`;
  6. `finish_compaction` и `sync_room`, затем `learn_windows(job.provider).await` и `emit`;
  7. пауза перед повтором, если она есть.
  Любое «нет» на шагах 1–3 — выход во внешнее ожидание.
- `async fn run_compaction(this: &Arc<Backend>, app: &tauri::AppHandle, job: &compaction::Job) -> Result<(), String>` — `context::compress_with(job.entries.clone(), job.checkpoint.clone(), job.target, job.budget, …)`:
  - часть — `this.clients().compress(job.provider, &chunk.prompt, job.cancel.clone())`. У Antigravity перед запросом: если `translator.waiting()`, поднять `job.cancel` и вернуть «Запрос отменён», ничего не отправляя. Так сжатие уступает переводу между частями: готовая часть уже сохранена, сжатие продолжится позже. Идущую часть перевод не прерывает: прерванный запрос тратит лимит впустую;
  - сохранение — `save_compaction` под замком сессии и `sync_saved_room`; `emit` — после замка;
  - отмена — поднят `job.cancel` или `this.closing`.
- `translation_refused` становится `async fn background_refused(&self, provider: ProviderId)` и берёт каталог через `settled_catalog().await`: во время ответа клиент Claude занят весь запрос. Его зовут оба цикла. `show_translation_refusal` становится `show_background_refusal`. Тест `a_refused_translation_shows_on_the_card_unless_a_login_owns_it` — `a_refused_background_request_shows_on_the_card_unless_a_login_owns_it`.

**Ответ и итог.**
- `begin_generation:648` — `turns.hold_for_answer(provider)`.
- После ошибки (`lib.rs:685-687`) каталог берётся через `settled_catalog().await` вместо `catalog_snapshot`.
- `prepare_context`:
  1. `context::ready_prompt(&room.entries, &checkpoint, budget, summary, &room.prep)`. Если запрос помещается — сразу `(prompt, room.entries.len())`. Это обычный путь во время звонка.
  2. Иначе `turns.await_compaction(provider, || cancel || closing)`. Пока кнопка ждёт, под разговором видна строка фонового сжатия.
  3. Память — свежая из сессии, если открыта та же комната и её `memory_through <= room.entries.len()`. Иначе — память снимка.
  4. `context::prepare_with(…)`. Часть — `this.clients().compress(provider, &chunk.prompt, cancel.clone())` вместо `reset_context` и `answer`. Статус «Сжимаю историю · часть…» и сохранение — как сейчас.
  5. `ButtonCompaction` живёт до конца `prepare_context`.

**Расшифровка и окно.**
- `start_listening`: сразу после блока с `view.listening = true` (замок `view` уже отпущен) — под замком сессии `compactor.set_listening(true)` и `sync_room`; после `emit` — `turns.wake()`.
- Конец расшифровки (`lib.rs:583-589`): до замка `view` — `compactor.set_listening(false)` и `sync_room`.
- `sync_room` пишет `view.compaction = session.compaction_view()` и при открытой комнате, и без неё.

- [ ] **Шаг 1: Написать падающие тесты в `turn_tests`.**
  - В `an_answer_takes_the_service_from_translation_and_gives_it_back` ожидание на `lib.rs:1572` — `turns.translate.notified()`.
  - Помощник и четыре теста:

```rust
const BUDGET: usize = 52_428;
/// A room past the threshold of background compression, with listening on.
fn long_room() -> (PathBuf, Arc<Mutex<RoomSession>>, Turns) {
    let directory = std::env::temp_dir().join(format!("sobesednik-lanes-{:032x}", rand::random::<u128>()));
    let mut room = RoomSession::new(rooms::RoomStore::open(directory.clone()).unwrap());
    room.create().unwrap();
    for index in 0..200 { room.add_utterance("user", &format!("{index}: {}", "слово ".repeat(25)), Instant::now()).unwrap(); }
    room.compactor.set_listening(true);
    let session = Arc::new(Mutex::new(room));
    let turns = Turns::new(session.clone());
    (directory, session, turns)
}

#[tokio::test]
async fn an_answer_does_not_wait_for_a_background_compression() {
    let (directory, session, turns) = long_room();
    let lane = turns.try_compaction(ProviderId::Claude).expect("дорожка свободна");
    let job = session.lock().unwrap().next_compaction(ProviderId::Claude, BUDGET).expect("история перешла порог");
    let answer = tokio::time::timeout(Duration::from_secs(1), turns.hold_for_answer(ProviderId::Claude)).await.expect("ответ не ждёт сжатия");
    assert!(!job.cancel.load(Ordering::Acquire), "ответ не отменяет сжатие");
    assert!(turns.try_compaction(ProviderId::Claude).is_none(), "второе сжатие не начинается");
    drop(answer);
    // A change of connection cancels the compression, waits for its end and starts no other.
    let change = tokio::spawn({ let turns = turns.clone(); async move { turns.hold(ProviderId::Claude).await } });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(job.cancel.load(Ordering::Acquire) && !change.is_finished());
    session.lock().unwrap().finish_compaction(&job, Err("Запрос отменён".into()));
    drop(lane);
    let change = tokio::time::timeout(Duration::from_secs(1), change).await.expect("подключение меняется после сжатия").unwrap();
    assert!(session.lock().unwrap().next_compaction(ProviderId::Claude, BUDGET).is_none(), "пока меняется подключение, сжатие не начинается");
    drop(change);
    assert!(session.lock().unwrap().next_compaction(ProviderId::Claude, BUDGET).is_some());
    drop(turns); drop(session);
    fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn the_button_waits_for_a_running_compression_instead_of_starting_another() {
    let (directory, session, turns) = long_room();
    let lane = turns.try_compaction(ProviderId::Claude).unwrap();
    let waiting = tokio::spawn({ let turns = turns.clone(); async move { turns.await_compaction(ProviderId::Claude, || false).await } });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!waiting.is_finished(), "кнопка ждёт идущее сжатие");
    assert!(session.lock().unwrap().next_compaction(ProviderId::Claude, BUDGET).is_none(), "пока ждёт кнопка, новое сжатие не начинается");
    drop(lane);
    let button = tokio::time::timeout(Duration::from_secs(1), waiting).await.expect("кнопка дождалась").unwrap().unwrap();
    assert!(turns.try_compaction(ProviderId::Claude).is_none(), "кнопка держит дорожку");
    // The end of the background job already woke the loop: that wake is used up first.
    let _ = tokio::time::timeout(Duration::from_millis(50), turns.compact.notified()).await;
    drop(button);
    tokio::time::timeout(Duration::from_secs(1), turns.compact.notified()).await.expect("конец кнопки будит фоновое сжатие");
    assert!(session.lock().unwrap().next_compaction(ProviderId::Claude, BUDGET).is_some());
    drop(turns); drop(session);
    fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn waiting_for_the_compression_stops_when_the_answer_is_cancelled() {
    let (directory, session, turns) = long_room();
    let lane = turns.try_compaction(ProviderId::Claude).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let waiting = tokio::spawn({
        let turns = turns.clone(); let cancel = cancel.clone();
        async move { turns.await_compaction(ProviderId::Claude, move || cancel.load(Ordering::Acquire)).await.map(drop) }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    cancel.store(true, Ordering::Release);
    let stopped = tokio::time::timeout(Duration::from_secs(1), waiting).await.expect("отмена прекращает ожидание").unwrap();
    assert_eq!(stopped.unwrap_err(), "Запрос отменён");
    drop(lane);
    assert!(session.lock().unwrap().next_compaction(ProviderId::Claude, BUDGET).is_some(), "отменённая кнопка не держит сжатие");
    drop(turns); drop(session);
    fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn an_antigravity_compression_gives_way_to_an_answer() {
    let (directory, session, turns) = long_room();
    let lane = turns.try_compaction(ProviderId::Antigravity).expect("сервис свободен");
    let job = session.lock().unwrap().next_compaction(ProviderId::Antigravity, BUDGET).unwrap();
    assert!(turns.try_translation(ProviderId::Antigravity).is_none(), "у Antigravity один запрос за раз");
    let answer = tokio::spawn({ let turns = turns.clone(); async move { turns.hold_for_answer(ProviderId::Antigravity).await } });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(job.cancel.load(Ordering::Acquire), "ответ отменяет сжатие");
    drop(lane);
    drop(tokio::time::timeout(Duration::from_secs(1), answer).await.expect("ответ получил сервис").unwrap());
    drop(turns); drop(session);
    fs::remove_dir_all(directory).unwrap();
}
```

- [ ] **Шаг 2: Написать падающий тест в `close_tests`.**

```rust
#[test]
fn background_compression_asks_what_the_answer_button_asks() {
    let mut view = AppState::new(Settings::defaults(Path::new("C:/test")));
    view.settings.provider = "claude".into();
    view.providers.claude = ProviderState { connected: true, budget_confirmed: true, selected_model: Some("sonnet".into()),
        models: vec![UiModel { id: "sonnet".into(), name: "Sonnet".into(), context_window: Some(200_000) }], ..Default::default() };
    assert_eq!(compaction_service(&view), Some((ProviderId::Claude, 160_000)));
    view.busy = true;
    assert_eq!(compaction_service(&view), Some((ProviderId::Claude, 160_000)), "сжатие идёт и во время ответа");
    view.providers.claude.budget_confirmed = false;
    assert_eq!(compaction_service(&view), None);
    view.providers.claude.budget_confirmed = true;
    view.providers.claude.loading = true;
    assert_eq!(compaction_service(&view), None);
    view.settings.provider = "antigravity".into();
    view.providers.antigravity = ProviderState { selected_model: Some("agy".into()),
        models: vec![UiModel { id: "agy".into(), name: "Agy".into(), context_window: None }], ..Default::default() };
    assert_eq!(compaction_service(&view), Some((ProviderId::Antigravity, 52_428)));
}
```

- [ ] **Шаг 3: Запустить тесты и убедиться, что новые падают.**

- [ ] **Шаг 4: Перестроить `Turns` и `Hold`; добавить `Lane` и `ButtonCompaction`.**

- [ ] **Шаг 5: Добавить `AppState.compaction`, `compaction_service`, `spawn_compaction`, `run_compaction` и `background_refused`; подключить расшифровку и `sync_room`.**

- [ ] **Шаг 6: Перевести `begin_generation` и `prepare_context`.**

- [ ] **Шаг 7: Запустить все тесты Rust и убедиться, что всё проходит.**

---

### Задача 8: Строка под разговором

**Файлы:**
- Изменить: `src/types.ts:110-153` — `compaction` в `AppState` и в `emptyState`.
- Изменить: `src/room-helpers.ts` — `footerLines`.
- Изменить: `src/conversation-panel.tsx:64-67, 121` — свойство `compaction` и подвал.
- Изменить: `src/app.tsx:144` — `compaction={state.compaction}`.
- Изменить: `src/styles.css:252` — строки подвала друг под другом.
- Изменить: `src/testing/entry.tsx` — помощник `compactionState`.
- Создать: `tools/browser-check/compaction.spec.mjs`.
- Тесты: `src/room-helpers.test.mjs`, `tools/browser-check/compaction.spec.mjs`.

**Связи:**
- Берёт из задачи 7: поле `compaction` в состоянии окна — строка или `null`.
- `export function footerLines(contextStatus: string, compaction: string | null, listening: boolean): string[]` — сначала ход ответа, под ним надпись фонового сжатия. Если обеих нет и расшифровка не идёт — «Реплики сохраняются на этом компьютере». Если обеих нет во время расшифровки — пусто, подвала нет.

- [ ] **Шаг 1: Написать падающий тест Node** в `room-helpers.test.mjs`. В импорт из `./room-helpers.ts` (строка 3) добавить `footerLines`.

```js
test('the footer shows the answer and the background compression one under the other', () => {
  assert.deepEqual(footerLines('', null, false), ['Реплики сохраняются на этом компьютере']);
  assert.deepEqual(footerLines('', null, true), []);
  assert.deepEqual(footerLines('Собираю реплики для ответа…', 'Сжимаю начало разговора заранее…', true),
    ['Собираю реплики для ответа…', 'Сжимаю начало разговора заранее…']);
  assert.deepEqual(footerLines('', 'Сжатие заранее остановлено: достигнут лимит подписки', false),
    ['Сжатие заранее остановлено: достигнут лимит подписки']);
});
```

- [ ] **Шаг 2: Написать падающие проверки в браузере.**
  - Помощник среды: `compactionState: async (text: string | null) => { state.compaction = text; await publish(); }`. После `reset()` надпись — `null`.
  - `compaction.spec.mjs` начинается так же, как `translation.spec.mjs:1-18`.
  - `background compression shows under the conversation and does not hold the answer`:
    1. «Начать расшифровку», затем `speech('system', 'Как вы оцените риски?')`;
    2. `compactionState('Сжимаю начало разговора заранее…')` — у `page.locator('.context-footer span')` текст `['Сжимаю начало разговора заранее…']`;
    3. кнопка «Получить ответ» доступна: сервис для ответов в тестовой среде уже готов. После нажатия в `calls(page, 'request_answer')` один вызов, а строки подвала — `['Собираю реплики для ответа…', 'Сжимаю начало разговора заранее…']`. Ответ в тестовой среде идёт 450 мс, поэтому обе строки проверять одним `toHaveText` со списком. Кнопку искать, как в `connections.spec.mjs:73`.
  - `a stopped compression shows its reason until it is cleared`:
    1. `compactionState('Сжатие заранее остановлено: достигнут лимит подписки')` — надпись видна, «Реплики сохраняются на этом компьютере» нет;
    2. `compactionState(null)` — снова «Реплики сохраняются на этом компьютере».

- [ ] **Шаг 3: Запустить проверки и убедиться, что новые падают.**

- [ ] **Шаг 4: Сделать подвал.** `ConversationPanel` получает `compaction: string | null` и рисует `footerLines(contextStatus, compaction, listening)`. Каждая строка — свой `<span>`. Нет строк — нет подвала. У `.context-footer` — `flex-direction: column; align-items: flex-start; gap: 2px`.

- [ ] **Шаг 5: Запустить тесты Node, проверку типов и все проверки в браузере.** Всё проходит.

---

### Задача 9: Описание, версия и общая проверка

**Файлы:**
- Изменить: `README.md` — «Блоки фраз» (строка 41) и последний абзац «Что сохраняется» (строка 130).
- Изменить версию на `0.7.0`:
  - `package.json:3`;
  - `package-lock.json:3` и `:9`;
  - `src-tauri/tauri.conf.json:4`;
  - `src-tauri/Cargo.toml:3`;
  - `src-tauri/Cargo.lock` — пакет `while-we-talk`, строка 4959;
  - `README-build.md:37` — имя установщика.
- Временно: тест замера в `context.rs` (шаг 5). После замера удалить.

- [ ] **Шаг 1: Дописать README.** Коротко, как соседние разделы.
  - «Блоки фраз»: модель получает разговор такими же блоками; у блока один заголовок с номерами реплик, источником и временем.
  - «Что сохраняется», абзац о длинном разговоре:
    - начало длинного разговора пересказывается в краткую память, исходные записи остаются в комнате;
    - пока идёт расшифровка, это делается заранее, в фоне, поэтому «Получить ответ» не ждёт; под разговором видно «Сжимаю начало разговора заранее…»;
    - фоновое сжатие тратит лимит подписки, но только пока идёт расшифровка; без неё пересказ делает кнопка ответа или итога, когда нужно;
    - последние реплики всегда идут модели дословно;
    - после отказа сервиса фоновое сжатие останавливается до следующего включения расшифровки; причина видна под разговором;
    - у Claude приложение узнаёт размер окна модели после первого ответа и запоминает его; пересказ у Claude идёт без размышления.

- [ ] **Шаг 2: Поднять версию до 0.7.0** во всех местах из списка. Затем `cd src-tauri; & "$env:USERPROFILE\.cargo\bin\cargo.exe" check --quiet` → без ошибок.

- [ ] **Шаг 3: Прогнать все проверки из общих требований.** Rust, Node, типы, браузер — всё проходит.

- [ ] **Шаг 4: Проверить Linux-сборку в WSL.** Команда из общих требований. Тесты Rust проходят, включая три теста на поддельной программе Claude Code. Новых предупреждений нет.

- [ ] **Шаг 5: Замерить размер на сохранённых комнатах.** Без запросов к модели.
  - Временный тест `saved_rooms_take_about_half_as_much` с `#[ignore]` в `context.rs`. Он читает файлы `*.json` из папки в переменной `WWT_ROOMS_DIR` как `rooms::Room`.
  - Для каждой комнаты печатает только числа: реплик; минут от первой реплики до последней; старый размер истории; новый — `history_len(&room.entries, 0)`. Старый размер — сумма по репликам: `\n[Сообщение {json}]\n`, текст и `\n`. Здесь json — поля удалённого `entry_header`: `index`, `id`, `source`, `at`, `from_utf8_byte` = 0, `total_utf8_bytes`. Текст реплик не печатать. Нечитаемые файлы пропускать.
  - Запуск: `$env:WWT_ROOMS_DIR = "$env:APPDATA\local.sobesednik.desktop\rooms"; cd src-tauri; & "$env:USERPROFILE\.cargo\bin\cargo.exe" test --lib saved_rooms -- --ignored --nocapture`.
  - Ожидаемо: новый размер примерно вдвое меньше старого; час звонка — 55–78 КБ. Числа — в отчёт. Тест удалить.

- [ ] **Шаг 6: Проверить настоящее окно.**
  - Перед сборкой убедиться, что While We Talk пользователя закрыт. Самому приложение пользователя не закрывать: если оно открыто, попросить пользователя закрыть его.
  - Собрать из Bash отдельным процессом: `cd /d/projects/voice-assistant-rust && powershell.exe -NoProfile -ExecutionPolicy Bypass -File Build.ps1 > artifacts/real-app-check/last-build.log 2>&1`. Сборка готова, если в логе есть строка `Build ready`, а у `desktop-dist\WhileWeTalk.exe` новое время. Пока идёт сборка, файлы в `src/` не править.
  - Запустить `node artifacts/real-app-check/audit.mjs D:\projects\voice-assistant-rust\desktop-dist\WhileWeTalk.exe` → проходит. Сценарий не меняется: он работает в своей новой комнате, где история короткая и фоновое сжатие не начинается.
  - «Получить ответ» не нажимать. Длинные комнаты пользователя с включённой расшифровкой не открывать: там фоновое сжатие тратит лимит.

- [ ] **Шаг 7: Живая проверка — только с согласия пользователя.** Спросить пользователя. Если он согласен:
  - один ответ Claude: в `claude-windows.json` появилось окно модели, а у модели в «Подключениях» — окно;
  - вопрос, заданный через звук компьютера, получает ответ именно на него;
  - сжатие без размышления, например кнопкой ответа в длинной комнате без расшифровки.
  Без согласия не делать и написать об этом в отчёте.
