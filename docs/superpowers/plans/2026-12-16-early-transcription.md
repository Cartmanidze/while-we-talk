# Расшифровка с опережением — план работ

> **Для исполнителя:** обязательный навык — superpowers:subagent-driven-development (рекомендуется) или superpowers:executing-plans. Шаги отмечаются флажками (`- [ ]`).

**Цель:** заевшая фраза больше не подвешивает расшифровку на секунды, фраза показывается до записи на диск, а на видеокарте фраза короче 5 с расшифровывается заранее, во время паузы, и появляется через 0,66–0,72 с после конца речи вместо 0,8–0,95 с.

**Устройство:** Рабочий процесс Whisper ограничивает длину текста фразы её длительностью и проверяет звук средствами numpy. `RoomSession` сначала отдаёт фразу окну, потом пишет комнату на диск. Нарезка (`Segmenter`) во время паузы снимает пробную копию фразы: после 250 мс ровной тишины и только когда расшифровка идёт на видеокарте. Готовая фраза несёт номер копии, если после копии была одна ровная тишина. Новый модуль `early.rs` решает, что поток распознавания берёт в работу и годится ли пробный текст готовой фразе. В `start_listening` остаются потоки и связь с окном.

**Технологии:** Rust (Tauri 2, потоки `std`, serde_json), Python 3 (faster-whisper 1.2.1, numpy, unittest).

**Замысел:** `docs/superpowers/specs/2026-12-15-early-transcription-design.md`. Исполнитель читает его вместе с планом. Раздел «Уточнения при составлении плана» в конце замысла — часть требований.

## Общие требования

- В плане нет шагов коммита. Исполнитель не запускает `git commit` и `git push`: коммит делается только по отдельной просьбе пользователя.
- Рабочая папка перед началом чистая, кроме файла замысла и этого плана. Их не трогать. Всё, что изменит работа по плану, проверяющий потом получает командой `git diff HEAD`.
- Задачи идут по порядку. Что задача берёт у соседей, написано в её «Связях». Между задачами 4 и 5 компилятор предупреждает о неиспользуемом коде в `early.rs`; после задачи 5 новых предупреждений нет.
- Границы фраз не меняются. Все прежние тесты нарезки в `audio.rs` проходят без правок ожиданий. Единственная правка в них — поле `early: None` в одном литерале `AudioSegment`.
- Интерфейс (React), состав `AppState` и формат файла комнаты не меняются.
- Тексты для пользователя прежние, буква в букву: «Последняя фраза появилась через {:.2} с», «Распознавание не успевает за звуком. Слушание остановлено.», «Распознавание закрыто».
- Числа из замысла:
  - предел длины текста на один проход — `32 + 15 × секунды звука`, не больше остатка окна модели;
  - копия снимается после 250 мс без голоса и 250 мс ровной тишины, не позже чем за 150 мс до закрытия фразы, только у фразы короче 5 с;
  - фон — самые тихие 100 мс фразы; громкость усредняется за 50 мс; ровная тишина — звук не громче большего из двух чисел: 1,5 фона и 0,0001;
  - готовых фраз в очереди — не больше 6.
- Пробный текст сам по себе нигде не появляется: ни в окне, ни в комнате, ни в диагностике. В диагностику не пишется текст фраз вообще.
- Репозиторий открыт всем. В код, тесты и документы не попадают имена людей и пути вида `C:\Users\<имя>`.
- Команды проверки, PowerShell, из корня проекта:
  - Rust: `cd src-tauri; & "$env:USERPROFILE\.cargo\bin\cargo.exe" test --lib --quiet` → `test result: ok`, ни одного `FAILED`. Один модуль: добавить его имя, например `... test --lib early:: --quiet`. В Bash сначала `export PATH="$HOME/.cargo/bin:$PATH"`.
  - Python: `cd src-tauri\resources; C:\Python314\python.exe -X utf8 -m unittest test_whisper_worker` → `OK`. Нужен Python с faster-whisper.
  - Linux: `wsl.exe -d Ubuntu-22.04 -- bash /mnt/d/projects/voice-assistant-rust/artifacts/real-app-check/linux-check.sh` через инструмент PowerShell → тесты Rust и Python проходят. Первый запуск WSL идёт минуты.
- Проверки на настоящей модели берут настройки из переменных среды. На этом ноутбуке:

  ```powershell
  $env:WWT_TEST_PYTHON = 'C:\Python314\python.exe'
  $env:WWT_TEST_CUDA = 'D:\projects\identityproxy-feasibility-check\whisper\cuda-libs'
  $env:WWT_TEST_MODEL = 'small'
  $env:WWT_TEST_SPEECH_F32 = "$PWD\artifacts\real-app-check\speech-speed\early\speech-ru.f32"
  ```

  Запись `speech-ru.f32` делает шаг 1 задачи 1. Папка `artifacts` в git не попадает.
- Русский текст в выводе PowerShell превращается в «?». Вывод с русским текстом писать в файл UTF-8 и читать инструментом Read.
- Код со строками вроде `'\n'` писать инструментом Edit или Write, а не через heredoc в Bash: там обратная черта портится.

## На что смотреть при проверке

Случаи, которые замысел подразумевает, но тестами не называет. У каждого теперь есть тест.

1. **Комната с переводом.** Фраза показана, но ещё не записана. В эти 20 мс шапка комнаты не должна считать её пропущенной для перевода, иначе счётчик мигает на каждой фразе. Тест: задача 2, `the_window_learns_about_a_phrase_before_the_disk_and_translation_after_it`.
2. **Звук компьютера только что включился**, или прошлая фраза закрылась меньше 100 мс назад. Перед голосом нет звука, фон неизвестен. Тихое ровное окончание такой фразы не должно сойти за тишину. Тест: задача 3, `a_phrase_without_sound_before_the_voice_gets_a_copy_only_while_no_packets_arrive`.
3. **Пользователь остановил расшифровку посреди паузы.** Копия ждёт или расшифровывается, а готовая фраза приходит от остановки. Фраза должна появиться один раз и со всем текстом. Тесты: задача 3, `stopping_or_a_gap_in_the_stream_during_the_pause_keeps_the_number`; задача 4, `a_closed_phrase_drops_only_its_own_waiting_copy` и `after_closing_the_phrases_still_come_out_and_the_copy_does_not`.
4. **Наушники для звонков и колонки вместе.** Звук компьютера режут две нарезки сразу. Текст копии одного устройства не должен достаться фразе другого. Тесты: задача 3, `copies_of_different_splitters_never_share_a_number`; задача 4, `an_early_text_is_refused_when_anything_it_was_decoded_with_has_changed`.
5. **Устройство отдаёт звук пакетами не по 10 мс.** Правило тишины считает длительность, а не число пакетов. Тест: задача 3, `packets_of_twenty_milliseconds_follow_the_same_rule`.

---

### Задача 1: Предел длины текста и быстрая проверка звука

**Файлы:**
- Изменить: `src-tauri/resources/whisper_worker.py` — `read_audio`, `WhisperInference`.
- Тесты: `src-tauri/resources/test_whisper_worker.py`.
- Создать вне git: `artifacts/real-app-check/speech-speed/early/make_f32.py`.

**Связи:**
- Берёт: ничего.
- Даёт задаче 6: запись `speech-ru.f32` и класс тестов `RealModelTests`.

> **Исправлено при выполнении, 2026-12-16.** Правило `token_limit` и числа в тестах этой задачи оказались неверными. `max_new_tokens` в faster-whisper действует как половина суммы «начало запроса плюс это число», и предел вышел бы вдвое строже формулы: длинная быстрая речь теряла последние слова. В коде сделано так: `allowed_tokens(samples)` — это `32 + 15 × секунды`, а просится `min(max(N, 2N − P), окно − P)`, где `P` — длина начала запроса. Тест `test_a_phrase_the_model_never_ends_stops_at_the_limit` заменён на `test_a_decoding_loop_stops_where_the_limit_says`. Добавлен `test_the_limit_leaves_long_fast_speech_whole`: ему нужна переменная `WWT_TEST_FAST_SPEECH_F32`, запись делает `make_fast_f32.py` рядом с `make_f32.py`. Фраза о заевших повторах для README в задаче 6 смягчена. Подробности и новые числа — в замысле, раздел «Уточнение при выполнении: предел длины». Ниже текст задачи оставлен как был.

**Правила:**
- Константы модуля рядом с `STUCK_REPEATS`: `TOKENS_BASE = 32`, `TOKENS_PER_SECOND = 15`.
- `WhisperInference.prompt_tokens(self, hint) -> int` — со скольких кусочков начинается запрос к модели. Считает сам faster-whisper: `len(self.model.get_prompt(tokenizer, [], hotwords=hint.strip() or None))`, где `tokenizer = Tokenizer(self.model.hf_tokenizer, self.model.model.is_multilingual, task='transcribe', language='en')`, а `Tokenizer` — `faster_whisper.tokenizer.Tokenizer`, импорт внутри метода. Язык на длину не влияет.
- `WhisperInference.token_limit(self, samples, hint) -> int` — `min(TOKENS_BASE + int(TOKENS_PER_SECOND * samples / 16000), self.model.max_length - self.prompt_tokens(hint))`.
- В `transcribe` в `options` добавляется `max_new_tokens=self.token_limit(len(audio), hint)`. Он попадает в оба вызова комнаты «ru+en». Остальные настройки, `trim_repeats` и `STUCK_REPEATS` не меняются.
- `read_audio` проверяет звук так: `np.isfinite(np.frombuffer(data, dtype='<f4')).all()`. numpy импортируется внутри функции: сообщение `ready` должно уходить до тяжёлых импортов, а к первой фразе numpy уже загружен прогревом. Ошибка прежняя: `ValueError('nonfinite_audio')`. Импорты `math` и `struct` убрать, если они больше не нужны.

- [ ] **Шаг 1: Сделать запись для проверок на настоящей модели.** Создать `artifacts/real-app-check/speech-speed/early/make_f32.py`:

```python
"""Joins WAV files (16 kHz, mono, 16 bit) into one float32 recording with a second of silence before each and after
the last. Usage: python make_f32.py <out.f32> <wav>..."""
import sys
import wave

import numpy as np

parts = []
for path in sys.argv[2:]:
    parts.append(np.zeros(16000, dtype='<f4'))
    with wave.open(path) as source:
        parts.append(np.frombuffer(source.readframes(source.getnframes()), dtype='<i2').astype('<f4') / 32768)
parts.append(np.zeros(16000, dtype='<f4'))
np.concatenate(parts).astype('<f4').tofile(sys.argv[1])
```

Запуск из корня проекта: `C:\Python314\python.exe -X utf8 artifacts\real-app-check\speech-speed\early\make_f32.py artifacts\real-app-check\speech-speed\early\speech-ru.f32 (Get-ChildItem artifacts\real-app-check\speech-speed\early\tts\ru_0[1-6].wav).FullName`. Ожидание: файл `speech-ru.f32` размером больше 1 МБ.

- [ ] **Шаг 2: Записать, что сейчас выходит на записи с настоящими повторами.** `C:\Python314\python.exe -X utf8 artifacts\real-app-check\speech-lang\worker_lang_check.py artifacts\real-app-check\speech-lang\tts3 artifacts\real-app-check\speech-speed\early\tts3-before.txt $env:WWT_TEST_CUDA`. Файл понадобится в шаге 8.

- [ ] **Шаг 3: Написать падающие тесты.** В `test_whisper_worker.py` добавить `import os`, `import time`, `import types`. Поддельным моделям нужно то, что рабочий процесс читает у настоящей:

```python
class FakeTokens:
    """The tokenizer file of a model: one token for every letter of a hint, some id for every special token."""

    def token_to_id(self, token):
        return 50257

    def encode(self, text, add_special_tokens=False):
        return types.SimpleNamespace(ids=[0] * len(text))


class PromptParts:
    """What the worker reads from a loaded model to count the start of a request. The request itself is built by
    faster-whisper's own get_prompt."""
    max_length = 448
    hf_tokenizer = FakeTokens()

    def get_prompt(self, *arguments, **options):
        from faster_whisper import WhisperModel
        return WhisperModel.get_prompt(self, *arguments, **options)
```

`RecordingModel` и `FakeWhisperModel` наследуют `PromptParts`. В `RecordingModel.__init__` добавить `self.model = types.SimpleNamespace(is_multilingual=True)`, классу `FakeNetwork` — `is_multilingual = True`.

В `ProtocolTests`:

```python
    def test_infinity_is_rejected_and_the_longest_phrase_passes(self):
        with self.assertRaisesRegex(ValueError, 'nonfinite'):
            read_audio(io.BytesIO(struct.pack('<3f', 0.1, math.inf, 0.2)), 3)
        data = speech_like(20.0)
        self.assertEqual(read_audio(io.BytesIO(data), 320000), data)
```

Этот тест проходит и до правки: он держит поведение, пока цикл меняется на numpy. Новый класс:

```python
class LimitTests(unittest.TestCase):
    def worker(self, probabilities=()):
        worker = WhisperInference(None, 'auto')
        worker.model, worker.model_name = RecordingModel([' Текст. '], probabilities), 'small'
        return worker

    def test_one_pass_may_write_32_tokens_and_15_more_for_each_second(self):
        for seconds, limit in ((0.5, 39), (1.0, 47), (2.0, 62), (20.0, 332)):
            worker = self.worker()
            worker.transcribe(speech_like(seconds), '')
            self.assertEqual(worker.model.calls[0]['max_new_tokens'], limit, seconds)

    def test_a_request_starts_with_three_tokens_and_a_hint_adds_its_own(self):
        worker = self.worker()
        self.assertEqual(worker.prompt_tokens('  '), 3)
        # The mark of a hint, a space and three letters, then the three tokens every request starts with.
        self.assertEqual(worker.prompt_tokens(' SSR '), 8)

    def test_the_limit_never_leaves_the_window_of_the_model(self):
        # 400 letters are the longest hint the app accepts. faster-whisper keeps 223 tokens of it, so the request
        # starts with 227 of the model's 448 tokens and 221 are left. Asked for more, faster-whisper raises an
        # error and the worker stops.
        worker = self.worker()
        hint = 'я' * 400
        worker.transcribe(speech_like(20.0), hint)
        self.assertEqual(worker.prompt_tokens(hint), 227)
        self.assertEqual(worker.model.calls[0]['max_new_tokens'], 221)

    def test_both_passes_of_a_mixed_room_carry_the_limit(self):
        worker = self.worker([('uk', 0.7), ('ru', 0.2), ('en', 0.1)])
        worker.transcribe(speech_like(2.0), '', 'ru+en')
        self.assertEqual([call['max_new_tokens'] for call in worker.model.calls], [62, 62])

    def test_the_spare_passes_stay(self):
        worker = self.worker()
        worker.transcribe(speech_like(), '')
        self.assertEqual(worker.model.calls[0]['temperature'], (0.0, 0.2, 0.4))
```

- [ ] **Шаг 4: Запустить и увидеть падение.** Команда Python из общих требований. Ожидание: `LimitTests` падают с `AttributeError: ... 'prompt_tokens'` и `KeyError: 'max_new_tokens'`, остальные тесты проходят.

- [ ] **Шаг 5: Внести правки в `whisper_worker.py`** по правилам задачи.

- [ ] **Шаг 6: Запустить тесты.** Ожидание: `OK`, упавших нет.

- [ ] **Шаг 7: Добавить проверку на настоящей модели** в `test_whisper_worker.py` и запустить её.

```python
REAL_SPEECH = os.environ.get('WWT_TEST_SPEECH_F32')


@unittest.skipUnless(REAL_SPEECH, 'Runs the real Whisper model. Needs WWT_TEST_SPEECH_F32 (16 kHz mono f32le). '
                                  'WWT_TEST_CUDA names the NVIDIA libraries, WWT_TEST_MODEL the model.')
class RealModelTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.worker = WhisperInference(os.environ.get('WWT_TEST_CUDA') or None, os.environ.get('WWT_TEST_MODEL') or 'auto')
        cls.worker.warmup()
        cls.speech = Path(REAL_SPEECH).read_bytes()

    def test_a_phrase_the_model_never_ends_stops_at_the_limit(self):
        # No recording makes the model loop on demand. With the end-of-text token forbidden it writes until
        # something stops it, as it does in a real loop.
        model = self.worker.model
        phrase = self.speech[64000:4 * 64000]
        limit = 32 + int(15 * len(phrase) / 64000)
        end_of_text = model.hf_tokenizer.token_to_id('<|endoftext|>')
        real, written, spent = model.transcribe, {}, {}

        def looping(limited):
            def transcribe(audio, **options):
                if not limited:
                    options['max_new_tokens'] = None
                segments, info = real(audio, suppress_tokens=[-1, end_of_text], **options)
                segments = list(segments)
                written[limited] = sum(len(segment.tokens) for segment in segments)
                return iter(segments), info
            return transcribe

        try:
            for limited in (True, False):
                model.transcribe = looping(limited)
                started = time.perf_counter()
                self.worker.transcribe(phrase, '', 'ru')
                spent[limited] = time.perf_counter() - started
        finally:
            del model.transcribe
        print(f'never-ending phrase of {len(phrase) / 64000:.1f} s: {spent[True]:.2f} s and {written[True]} tokens '
              f'with the limit, {spent[False]:.2f} s and {written[False]} tokens without')
        self.assertLessEqual(written[True], limit)
        self.assertGreater(written[False], 300)
        self.assertLess(spent[True] * 3, spent[False])

    def test_the_longest_hint_and_the_longest_phrase_fit_the_window(self):
        # Letters and commas the tokenizer cannot merge: the hint alone fills its half of the window.
        hint = 'ё, ' * 133
        self.assertEqual(self.worker.prompt_tokens(hint), 227)
        phrase = (self.speech * (20 * 64000 // len(self.speech) + 1))[:20 * 64000]
        self.assertIsInstance(self.worker.transcribe(phrase, hint, 'ru')['text'], str)
```

Запуск с переменными из общих требований: `cd src-tauri\resources; C:\Python314\python.exe -X utf8 -m unittest -v test_whisper_worker.RealModelTests`. Ожидание: оба теста проходят. Строка `never-ending phrase…` на видеокарте показывает около 0,4 с с пределом и несколько секунд без него. Числа записать в отчёт задачи. Без переменных оба теста пропускаются.

- [ ] **Шаг 8: Убедиться, что настоящие повторы целы.** Повторить команду шага 2 с выходом `tts3-after.txt`. Ожидание: тексты в `tts3-before.txt` и `tts3-after.txt` одинаковые, время фраз не выросло больше чем на 20 %.

---

### Задача 2: Фраза на экране до записи на диск

**Файлы:**
- Изменить: `src-tauri/src/session.rs` — `save`, `add_speech`, `translation_view`, новая `add_speech_shown`.
- Изменить: `src-tauri/src/lib.rs:764-780` — блок «фраза расшифрована» в потоке распознавания.
- Тесты: `mod tests` в `session.rs`.

**Связи:**
- Берёт: ничего.
- Даёт задаче 5:

```rust
/// A phrase of speech decoded in `language`. `shown` runs once the phrase is in the room in memory and before the
/// room is written: the window is told there. Translation learns about the phrase after the write.
/// Returns whether the phrase was new: an echo of the other source is not, and `shown` does not run for it.
pub fn add_speech_shown(&mut self, source: &str, text: &str, language: &str, when: Instant,
    shown: impl FnOnce(&RoomSession)) -> Result<bool, String>
```

**Правила `add_speech_shown`, по порядку:**
1. Нет открытой комнаты — ошибка «Сначала создай или открой комнату», как сейчас. Отражение чужого источника — `Ok(false)`, ничего не меняется.
2. Фраза добавляется в разговор. Комната в памяти догоняет разговор: `entries`, название, `updated_at` — то, что `save` делает перед записью.
3. Вызывается `shown(self)`.
4. Комната пишется на диск ровно такой, какой она была при `shown`: время изменения второй раз не обновляется.
5. Запись удалась — переводчик узнаёт о фразе (`translator.phrase_added`), если она ждёт перевода. Результат `Ok(true)`.
6. Запись не удалась — ошибка. Фраза остаётся в разговоре и в комнате в памяти, переводчик о ней не знает. Следующий `save` запишет её.
7. Между шагами 2 и 4 `translation_view()` не считает эту фразу пропущенной (`missed`). После шага 4 она считается как обычно.

`save` делится на две закрытые части: «обновить комнату в памяти» и «записать как есть». Для остальных вызывающих он работает как прежде. `add_speech` остаётся только для тестов: `#[cfg(test)]`, вызывает `add_speech_shown` с пустым `shown`.

- [ ] **Шаг 1: Написать падающие тесты** в `mod tests` файла `session.rs`. `translating_room` и `cleanup` в модуле уже есть. Приём с испорченным файлом взят из теста `closing_waits_for_a_successful_save_and_retry_preserves_ready_text` в `lib.rs`.

```rust
#[test]
fn the_window_learns_about_a_phrase_before_the_disk_and_translation_after_it() {
    let path = std::env::temp_dir().join(format!("sobesednik-session-{:032x}", rand::random::<u128>()));
    let (mut session, id) = translating_room(&path);
    let mut seen = None;
    let added = session.add_speech_shown("system", "Hello", "en", Instant::now(), |session| {
        let in_memory: Vec<String> = session.room.as_ref().unwrap().entries.iter().map(|entry| entry.text.clone()).collect();
        seen = Some((in_memory, session.store.load(&id).unwrap().entries.len(), session.translation_view(), session.translator.waiting()));
    }).unwrap();
    assert!(added);
    // Shown: in the room in memory, not in the file, not counted as missed, and translation has not heard of it.
    assert_eq!(seen, Some((vec!["Hello".to_string()], 0, TranslationView::default(), false)));
    assert_eq!(session.store.load(&id).unwrap().entries.len(), 1);
    assert!(session.translator.waiting());
    assert_eq!(session.translation_view(), TranslationView::default());
    drop(session); cleanup(path);
}
#[test]
fn a_phrase_that_could_not_be_written_stays_shown_and_waits_for_the_next_save() {
    let path = std::env::temp_dir().join(format!("sobesednik-session-{:032x}", rand::random::<u128>()));
    let (mut session, id) = translating_room(&path);
    let file = path.join(format!("{id}.json"));
    let original = std::fs::read(&file).unwrap();
    std::fs::write(&file, b"broken test file").unwrap();
    let mut shown = false;
    assert!(session.add_speech_shown("system", "Hello", "en", Instant::now(), |_| shown = true).is_err());
    assert!(shown);
    assert_eq!(session.room.as_ref().unwrap().entries.len(), 1);
    // As before this change: translation was not told, so the phrase is one that «Перевести» will send.
    assert!(!session.translator.waiting());
    assert_eq!(session.translation_view().missed, 1);
    std::fs::write(&file, original).unwrap();
    session.save().unwrap();
    assert_eq!(session.store.load(&id).unwrap().entries[0].text, "Hello");
    drop(session); cleanup(path);
}
#[test]
fn an_echo_of_the_other_source_is_neither_shown_nor_written() {
    let path = std::env::temp_dir().join(format!("sobesednik-session-{:032x}", rand::random::<u128>()));
    let mut session = RoomSession::new(RoomStore::open(path.clone()).unwrap());
    let (now, mut shown) = (Instant::now(), 0);
    assert!(session.add_speech_shown("system", "Привет, как дела", "ru", now, |_| shown += 1).is_err(), "no room is open");
    session.create().unwrap();
    assert!(session.add_speech_shown("system", "Привет, как дела", "ru", now, |_| shown += 1).unwrap());
    assert!(!session.add_speech_shown("microphone", "Привет, как дела", "ru", now + Duration::from_secs(1), |_| shown += 1).unwrap());
    assert_eq!((shown, session.conversation.entries().len()), (1, 1));
    drop(session); cleanup(path);
}
```

- [ ] **Шаг 2: Запустить и увидеть падение.** `... test --lib session:: --quiet`. Ожидание: ошибка компиляции `no method named add_speech_shown`.

- [ ] **Шаг 3: Написать `add_speech_shown` в `session.rs`** по правилам задачи.

- [ ] **Шаг 4: Перевести поток распознавания на новый порядок.** В `lib.rs` блок от `let mut room = decoder_this.session.lock().unwrap();` до `decoder_this.turns.wake();` становится таким. Блокировка комнаты держится от показа до записи: перевод и сжатие не вклиниваются между ними.

```rust
let mut room = decoder_this.session.lock().unwrap();
let saved = room.add_speech_shown(source, &text, &result.language, segment.speech_end, |room| {
    decoder_this.sync_room(room);
    decoder_this.view.lock().unwrap().audio_status = format!("Последняя фраза появилась через {:.2} с", segment.speech_end.elapsed().as_secs_f64());
    decoder_this.emit(&decoder_app);
});
let saved = decoder_this.sync_saved_room(&room, saved); drop(room);
match saved {
    Ok(true) => decoder_this.turns.wake(),
    Ok(false) => {}
    Err(error) => { *decoder_failure.lock().unwrap() = Some(error); decoder_stop.request_stop(); }
}
```

Второе событие окну после записи не нужно: состояние окна то же. При ошибке записи окно узнаёт о ней, когда расшифровка останавливается, как и сейчас.

- [ ] **Шаг 5: Запустить все тесты Rust.** Ожидание: `test result: ok`. Прежние тесты `add_speech` проходят без правок.

---

### Задача 3: Пробная копия в нарезке фраз

**Файлы:**
- Изменить: `src-tauri/src/audio.rs` — `AudioSegment`, `AudioEvent`, `Segmenter`, `EndpointStream::poll`, `follow`, `capture_source` (оба варианта), `start_capture`.
- Изменить: `src-tauri/src/audio_linux.rs:230` — вызов `start_capture` в тесте.
- Изменить: `src-tauri/src/lib.rs:746` и цикл событий звука — временно, до задачи 5.
- Тесты: `mod tests` в `audio.rs`.

**Связи:**
- Берёт: ничего.
- Даёт задачам 4, 5 и 6:

```rust
/// A copy of a phrase taken during the pause after it, before the pause has closed the phrase.
#[derive(Debug)]
pub struct EarlyCopy {
    /// Unique within the process. The closed phrase carries it if nothing but flat silence came after the copy.
    pub id: u64,
    pub source: AudioSource,
    pub samples: Vec<f32>,
    /// When the pause closes the phrase if nothing else is heard.
    pub closes_at: Instant,
}
// AudioSegment gets: pub early: Option<u64>  — the early copy this phrase is, plus flat silence.
// AudioEvent gets:   Early(EarlyCopy)
pub fn start_capture(microphone: Option<Endpoint>, system: Option<Endpoint>, early_copies: bool) -> Result<CaptureSession, String>
/// Splits a recording the way a live capture on the graphics card does: every phrase comes with the samples of the
/// early copy it closed with, if any.
#[cfg(test)]
pub fn split_phrases_with_copies(samples: &[f32]) -> Vec<(Vec<f32>, Option<Vec<f32>>)>
```

> **Исправлено при выполнении, 2026-12-16.** По итогам проверки со стороны в правило добавлен потолок: `FLAT_CEILING = VOICE_THRESHOLD / 2`, звук громче него ровным не считается, каким бы ни был фон. Тест `only_a_phrase_shorter_than_five_seconds_gets_a_copy` теперь проверяет длину фразы на случае «пакеты не приходят»: его прежний случай с шумом 0,0025 под потолком невозможен. Добавлен тест `sound_louder_than_half_the_voice_gate_is_never_silence`. Linux, вопреки тексту ниже, флаг `early_copies` не игнорирует, а передаёт нарезке: так на обеих системах один путь кода. Подробности — в замысле, раздел «Уточнение по итогам проверки со стороны». Ниже текст задачи оставлен как был.

**Постоянные** рядом с `VOICE_THRESHOLD`:

```rust
/// An early copy is taken after this long without a voice, all of it flat silence…
const EARLY_SILENCE: Duration = Duration::from_millis(250);
/// …and only while the pause still has this long to run: a later copy would not be decoded in time.
const EARLY_HEAD_START: Duration = Duration::from_millis(150);
/// Longer phrases close after a pause too short for a copy.
const EARLY_MAX_FRAMES: usize = SAMPLE_RATE as usize * 5;
/// The background of a phrase is its quietest stretch of this length.
const BACKGROUND_FRAMES: usize = SAMPLE_RATE as usize / 10;
/// Loudness is averaged over this long before it is compared with the background.
const FLAT_FRAMES: usize = SAMPLE_RATE as usize / 20;
/// Sound up to this many times the background is still the background.
const FLAT_FACTOR: f32 = 1.5;
static EARLY_IDS: AtomicU64 = AtomicU64::new(0);
```

**Новые поля `Segmenter`:** `early_copies: bool` (по умолчанию `false`), `background: Option<f32>`, `flat_frames: usize`, `early: Option<u64>`, `heard_until: Option<Instant>`.

**Правило ровной тишины.** Оно должно совпасть с замером буква в букву, поэтому записано полностью. Громкость отрезка из блоков — `sqrt(Σ уровень² × длина / Σ длина)`.

- Звук, сохранённый до голоса, входит в `blocks` блоками по 10 мс (`SAMPLE_RATE / 100` отсчётов, последний может быть короче), а не одним блоком, как сейчас.
- Фон известен, только если до голоса сохранено не меньше `BACKGROUND_FRAMES`. Тогда при начале фразы `background = Some(f32::INFINITY)`, иначе `None` до конца фразы. После принудительного деления у остатка фон неизвестен.
- Закрытый метод `fn weigh(&mut self, voiced: bool)` вызывается после каждого блока, добавленного в `blocks`, включая блоки до голоса, и раньше проверки «пора ли закрыть фразу». При `early_copies == false` он сразу выходит. Шаги:
  1. Если фон известен и блоков фразы уже набралось не меньше чем на `BACKGROUND_FRAMES`: `background = min(background, громкость самого короткого отрезка из целых блоков, который кончается этим блоком и не короче BACKGROUND_FRAMES)`.
  2. Блок ровный, если он не голос, фон известен и громкость самого короткого отрезка из целых блоков, который кончается этим блоком и не короче `FLAT_FRAMES` (или всех блоков фразы, если их меньше), не выше `max(FLAT_FACTOR × background, QUIET_BOUNDARY_THRESHOLD)`.
  3. Ровный: `flat_frames += длина блока`. Неровный: `flat_frames = 0`, `early = None`.
- Длина фразы в шагах 1 и 2 — сумма блоков, уже лежащих в `blocks`, а не `samples.len()`: звук до голоса попадает в `samples` весь сразу, а в `blocks` — блок за блоком.
- `heard_until` — конец последнего блока фразы.

**`fn early_copy(&mut self, now: Instant) -> Option<EarlyCopy>`** возвращает копию, когда выполнено всё сразу:
- `early_copies`, у фразы есть звук, `early` пуст;
- `now − last_voice ≥ EARLY_SILENCE`;
- `длительность(flat_frames) + (now − heard_until) ≥ EARLY_SILENCE` — время без пакетов считается ровной тишиной;
- `closes_at − now ≥ EARLY_HEAD_START`, где `closes_at = last_voice + closing_pause(samples.len())`;
- `samples.len() < EARLY_MAX_FRAMES`;
- фраза уже пережила бы `flush`: `samples.len() ≥ SAMPLE_RATE × 2 / 5` и `voiced_frames ≥ SAMPLE_RATE / 5`;
- громкость всей фразы на этот момент не ниже `VOICE_THRESHOLD`.

Тогда номер — `EARLY_IDS.fetch_add(1, …) + 1`, он же ложится в `self.early`, а в копию идёт `samples.clone()`.

**Закрытие фразы.**
- `flush`: `early` у готовой фразы — номер живой копии, если `rms(&samples) ≥ VOICE_THRESHOLD`, иначе `None`. Поля копии и тишины сбрасываются.
- `split_at_quietest`: у отданной части `early: None`; у остатка `early = None`, `flat_frames = 0`, `background = None`.
- `discontinuity` и `EndpointStream::close` идут через `flush` и номер сохраняют.

**Захват.**
- `fn emit_early(tx: &SyncSender<AudioEvent>, copy: EarlyCopy)` — `try_send`, результат отбрасывается: в полной очереди копия молча теряется.
- `EndpointStream::poll`: после `expire` — `if let Some(copy) = self.splitter.early_copy(Instant::now()) { emit_early(tx, copy); }`.
- `early_copies` идёт от `start_capture` через `capture_source(source, target, early_copies, tx, ready, stop)` в `follow(enumerator, source, early_copies, plan, changed, tx, stop)`. `follow` ставит `stream.splitter.early_copies` сразу после `EndpointStream::open`. Вариант `capture_source` для Linux принимает и не использует флаг: Whisper там идёт на процессоре.
- `split_phrases_with_copies`: `Segmenter` с `early_copies = true`, пакеты по 10 мс, после каждого `push` — `early_copy` с концом пакета, в конце `flush`.
- До задачи 5 в `lib.rs`: `audio::start_capture(mic, system, false)` и ветка `audio::AudioEvent::Early(_) => {}`.

Числа в тестах ниже посчитаны моделью этого правила на Python: `artifacts/real-app-check/speech-speed/early/rule_model.py` (вне git). Если тест расходится с кодом, сначала сверить с ней. `compare_detail.py` рядом сравнивает модель с правилом замера на случайном звуке.

- [ ] **Шаг 1: Написать падающие тесты** в `mod tests` файла `audio.rs`. В литерал `AudioSegment` теста `overflowing_phrase_queue_is_an_explicit_error` добавить `early: None`. В вызовы `start_capture` в игнорируемых тестах добавить `false`, в вызов `follow` — `false` после источника.

```rust
/// Feeds packets of `packet_ms` the way the Windows capture loop does: after every packet it asks for an early copy.
fn live(s: &mut Segmenter, value: f32, ms: u64, packet_ms: u64, origin: Instant, phrases: &mut Vec<AudioSegment>, copies: &mut Vec<EarlyCopy>) {
    for packet in 0..ms / packet_ms {
        let at = origin + Duration::from_millis(packet * packet_ms);
        phrases.extend(s.push(&vec![value; packet_ms as usize * 16], at).unwrap());
        copies.extend(s.early_copy(at + Duration::from_millis(packet_ms)));
    }
}
/// A splitter that takes early copies, after `before_ms` of silence and a second of voice.
fn spoken(before_ms: u64, t: Instant, phrases: &mut Vec<AudioSegment>, copies: &mut Vec<EarlyCopy>) -> Segmenter {
    let mut s = Segmenter::new(AudioSource::System);
    s.early_copies = true;
    live(&mut s, 0.0, before_ms, 10, t, phrases, copies);
    live(&mut s, 0.1, 1000, 10, t + Duration::from_millis(before_ms), phrases, copies);
    s
}
#[test]
fn an_early_copy_is_taken_once_after_a_quarter_second_of_flat_silence() {
    let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
    let mut s = spoken(400, t, &mut phrases, &mut copies);
    let end = t + Duration::from_millis(1400);
    live(&mut s, 0.0, 280, 10, end, &mut phrases, &mut copies);
    assert!(copies.is_empty(), "the first 50 ms still hold the voice in their average, then 250 ms must pass");
    live(&mut s, 0.0, 370, 10, end + Duration::from_millis(280), &mut phrases, &mut copies);
    assert_eq!((copies.len(), phrases.len()), (1, 1));
    // 200 ms before the voice, the second of voice and 290 ms of the pause.
    assert_eq!((copies[0].samples.len(), copies[0].closes_at), (23_840, end + Duration::from_millis(650)));
    assert_eq!((phrases[0].early, phrases[0].samples.len()), (Some(copies[0].id), 29_600));
    assert!(phrases[0].samples[..23_840] == copies[0].samples[..]);
}
#[test]
fn steady_noise_counts_as_silence_only_when_it_is_no_louder_than_before_the_voice() {
    // (level before the voice, level of the pause, whether the pause is flat)
    for (before, pause, flat) in [(0.0005, 0.0005, true), (0.0002, 0.0005, false)] {
        let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
        let mut s = Segmenter::new(AudioSource::Microphone);
        s.early_copies = true;
        live(&mut s, before, 400, 10, t, &mut phrases, &mut copies);
        live(&mut s, 0.1, 1000, 10, t + Duration::from_millis(400), &mut phrases, &mut copies);
        live(&mut s, pause, 650, 10, t + Duration::from_millis(1400), &mut phrases, &mut copies);
        assert_eq!((phrases.len(), copies.len(), phrases[0].early.is_some()), (1, usize::from(flat), flat), "{before} then {pause}");
    }
}
#[test]
fn a_voice_after_the_copy_cancels_it_and_the_next_pause_brings_a_new_one() {
    let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
    let mut s = spoken(400, t, &mut phrases, &mut copies);
    live(&mut s, 0.0, 300, 10, t + Duration::from_millis(1400), &mut phrases, &mut copies);
    live(&mut s, 0.1, 200, 10, t + Duration::from_millis(1700), &mut phrases, &mut copies);
    live(&mut s, 0.0, 650, 10, t + Duration::from_millis(1900), &mut phrases, &mut copies);
    assert_eq!((copies.len(), phrases.len()), (2, 1));
    assert_ne!(copies[0].id, copies[1].id);
    assert_eq!((phrases[0].early, copies[1].samples.len()), (Some(copies[1].id), 31_840));
    // Stopped right after the voice came back, the phrase carries no copy at all.
    let (mut phrases, mut copies) = (vec![], vec![]);
    let mut s = spoken(400, t, &mut phrases, &mut copies);
    live(&mut s, 0.0, 300, 10, t + Duration::from_millis(1400), &mut phrases, &mut copies);
    live(&mut s, 0.1, 200, 10, t + Duration::from_millis(1700), &mut phrases, &mut copies);
    assert_eq!((copies.len(), s.flush(t + Duration::from_millis(1900)).unwrap().early), (1, None));
}
#[test]
fn a_faint_sound_after_the_copy_cancels_it() {
    let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
    let mut s = spoken(400, t, &mut phrases, &mut copies);
    live(&mut s, 0.0, 300, 10, t + Duration::from_millis(1400), &mut phrases, &mut copies);
    // Three times quieter than the voice gate, ten times louder than the silence: the end of a word trailing off.
    live(&mut s, 0.001, 100, 10, t + Duration::from_millis(1700), &mut phrases, &mut copies);
    live(&mut s, 0.0, 250, 10, t + Duration::from_millis(1800), &mut phrases, &mut copies);
    assert_eq!((copies.len(), phrases.len(), phrases[0].early), (1, 1, None));
}
#[test]
fn a_copy_that_would_come_too_late_is_not_taken() {
    // The faint ending lasts 300 ms: flat silence is a quarter second old only 590 ms after the voice,
    // 60 ms before the pause closes the phrase.
    let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
    let mut s = spoken(400, t, &mut phrases, &mut copies);
    live(&mut s, 0.001, 300, 10, t + Duration::from_millis(1400), &mut phrases, &mut copies);
    live(&mut s, 0.0, 350, 10, t + Duration::from_millis(1700), &mut phrases, &mut copies);
    assert_eq!((copies.len(), phrases.len(), phrases[0].early), (0, 1, None));
}
#[test]
fn only_a_phrase_shorter_than_five_seconds_gets_a_copy() {
    // (level before the voice and in the pause, level of the voice, ms of voice, copies). Over steady noise a quiet
    // voice leaves a pause that is flat from its first packet: the copy is due 250 ms after the voice. A phrase of
    // five seconds closes 150 ms later, and gets none.
    for (noise, voice, ms, taken) in [(0.0, 0.1, 5000, 0), (0.0025, 0.0033, 5000, 0), (0.0025, 0.0033, 4000, 1)] {
        let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
        let mut s = Segmenter::new(AudioSource::System);
        s.early_copies = true;
        live(&mut s, noise, 400, 10, t, &mut phrases, &mut copies);
        live(&mut s, voice, ms, 10, t + Duration::from_millis(400), &mut phrases, &mut copies);
        live(&mut s, noise, 650, 10, t + Duration::from_millis(400 + ms), &mut phrases, &mut copies);
        assert_eq!((copies.len(), phrases.len(), phrases[0].early.is_some()), (taken, 1, taken == 1), "{ms} ms of voice at {voice}");
        if taken == 1 { assert_eq!(copies[0].samples.len(), 71_200); }
    }
}
#[test]
fn a_phrase_quieter_than_the_voice_gate_gets_no_number() {
    // (level of 300 ms of voice, copies taken). The first phrase is too quiet already when the copy is due.
    // The second is loud enough then, but not with the whole pause added.
    for (voice, taken) in [(0.0035, 0), (0.0053, 1)] {
        let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
        let mut s = Segmenter::new(AudioSource::Microphone);
        s.early_copies = true;
        live(&mut s, 0.0, 400, 10, t, &mut phrases, &mut copies);
        live(&mut s, voice, 300, 10, t + Duration::from_millis(400), &mut phrases, &mut copies);
        live(&mut s, 0.0, 650, 10, t + Duration::from_millis(700), &mut phrases, &mut copies);
        assert_eq!((copies.len(), phrases.len(), phrases[0].early), (taken, 1, None), "voice at {voice}");
    }
}
#[test]
fn a_sound_too_short_for_a_phrase_gets_no_copy() {
    let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
    let mut s = Segmenter::new(AudioSource::System);
    s.early_copies = true;
    live(&mut s, 0.0, 400, 10, t, &mut phrases, &mut copies);
    live(&mut s, 0.1, 100, 10, t + Duration::from_millis(400), &mut phrases, &mut copies);
    live(&mut s, 0.0, 800, 10, t + Duration::from_millis(500), &mut phrases, &mut copies);
    assert!(copies.is_empty() && phrases.is_empty());
}
#[test]
fn time_without_packets_counts_as_flat_silence() {
    let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
    let mut s = spoken(400, t, &mut phrases, &mut copies);
    let end = t + Duration::from_millis(1400);
    assert!(s.early_copy(end + Duration::from_millis(240)).is_none());
    let copy = s.early_copy(end + Duration::from_millis(250)).expect("a quarter second without packets");
    assert!(s.early_copy(end + Duration::from_millis(300)).is_none(), "one live copy at a time");
    assert!(s.expire(end + Duration::from_millis(640)).is_none());
    let phrase = s.expire(end + Duration::from_millis(650)).unwrap();
    assert_eq!((phrase.early, phrase.samples.len()), (Some(copy.id), 19_200));
    assert!(phrase.samples == copy.samples);
}
#[test]
fn a_phrase_without_sound_before_the_voice_gets_a_copy_only_while_no_packets_arrive() {
    // The sound of the computer has just started: there is no background to compare the pause with.
    let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
    let end = t + Duration::from_secs(1);
    let mut s = spoken(0, t, &mut phrases, &mut copies);
    live(&mut s, 0.0, 650, 10, end, &mut phrases, &mut copies);
    assert_eq!((copies.len(), phrases.len(), phrases[0].early), (0, 1, None));
    // No packets at all: the copy is the whole phrase, and the phrase closes as that very sound.
    let mut s = spoken(0, t, &mut phrases, &mut copies);
    let copy = s.early_copy(end + Duration::from_millis(250)).unwrap();
    assert_eq!(s.expire(end + Duration::from_millis(650)).unwrap().early, Some(copy.id));
    // One packet after the copy, even a silent one, and the phrase is no longer that sound.
    let mut s = spoken(0, t, &mut phrases, &mut copies);
    assert!(s.early_copy(end + Duration::from_millis(250)).is_some());
    assert!(s.push(&[0.0; 160], end + Duration::from_millis(300)).unwrap().is_empty());
    assert_eq!(s.expire(end + Duration::from_millis(650)).unwrap().early, None);
}
#[test]
fn stopping_or_a_gap_in_the_stream_during_the_pause_keeps_the_number() {
    for gap in [false, true] {
        let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
        let mut s = spoken(400, t, &mut phrases, &mut copies);
        live(&mut s, 0.0, 300, 10, t + Duration::from_millis(1400), &mut phrases, &mut copies);
        let now = t + Duration::from_millis(1700);
        let phrase = if gap { s.discontinuity(now) } else { s.flush(now) }.unwrap();
        assert_eq!((phrase.early, phrase.unreliable), (Some(copies[0].id), gap));
    }
}
#[test]
fn without_the_graphics_card_no_copy_is_taken() {
    let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
    let mut s = Segmenter::new(AudioSource::System);
    live(&mut s, 0.0, 400, 10, t, &mut phrases, &mut copies);
    live(&mut s, 0.1, 1000, 10, t + Duration::from_millis(400), &mut phrases, &mut copies);
    live(&mut s, 0.0, 650, 10, t + Duration::from_millis(1400), &mut phrases, &mut copies);
    assert_eq!((copies.len(), phrases.len(), phrases[0].early), (0, 1, None));
}
#[test]
fn packets_of_twenty_milliseconds_follow_the_same_rule() {
    let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
    let mut s = Segmenter::new(AudioSource::System);
    s.early_copies = true;
    live(&mut s, 0.0, 400, 20, t, &mut phrases, &mut copies);
    live(&mut s, 0.1, 1000, 20, t + Duration::from_millis(400), &mut phrases, &mut copies);
    live(&mut s, 0.0, 660, 20, t + Duration::from_millis(1400), &mut phrases, &mut copies);
    // Three packets are the shortest run of 50 ms, thirteen flat ones the shortest of 250 ms:
    // the copy comes 300 ms after the voice.
    assert_eq!((copies.len(), copies[0].samples.len()), (1, 24_000));
    assert_eq!((phrases.len(), phrases[0].early, phrases[0].samples.len()), (1, Some(copies[0].id), 29_760));
}
#[test]
fn copies_of_different_splitters_never_share_a_number() {
    // The main output and the device for calls are cut by two splitters of one source.
    let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
    for _ in 0..2 {
        let mut s = spoken(400, t, &mut phrases, &mut copies);
        live(&mut s, 0.0, 300, 10, t + Duration::from_millis(1400), &mut phrases, &mut copies);
    }
    assert_eq!(copies.len(), 2);
    assert_ne!(copies[0].id, copies[1].id);
}
#[test]
fn a_copy_that_does_not_fit_the_queue_is_dropped_without_an_error() {
    let (tx, rx) = mpsc::sync_channel(1);
    tx.send(AudioEvent::Level { source: AudioSource::System, dbfs: -20.0 }).unwrap();
    emit_early(&tx, EarlyCopy { id: 1, source: AudioSource::System, samples: vec![0.1; 6400], closes_at: Instant::now() });
    assert!(matches!(rx.try_recv(), Ok(AudioEvent::Level { .. })));
    assert!(rx.try_recv().is_err());
}
#[test]
fn a_forced_split_carries_no_number() {
    let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
    let mut s = Segmenter::new(AudioSource::System);
    s.early_copies = true;
    live(&mut s, 0.1, 21_000, 10, t, &mut phrases, &mut copies);
    assert_eq!((phrases.len(), phrases[0].early, copies.len()), (1, None, 0));
}
#[test]
fn a_recording_is_split_with_the_copies_its_phrases_closed_with() {
    let recording: Vec<f32> = [(0.0, 4800), (0.1, 16_000), (0.0, 16_000)].iter().flat_map(|(value, frames)| vec![*value; *frames]).collect();
    let phrases = split_phrases_with_copies(&recording);
    assert_eq!(phrases.len(), 1);
    assert_eq!((phrases[0].0.len(), phrases[0].1.as_ref().map(Vec::len)), (29_600, Some(23_840)));
}
```

- [ ] **Шаг 2: Запустить и увидеть падение.** `... test --lib audio:: --quiet`. Ожидание: ошибки компиляции — нет `EarlyCopy`, `early_copy`, `emit_early`, поля `early`.

- [ ] **Шаг 3: Внести правки в `audio.rs`, `audio_linux.rs` и временные правки в `lib.rs`** по правилам задачи.

- [ ] **Шаг 4: Запустить все тесты Rust.** Ожидание: `test result: ok`. Новые тесты проходят, прежние тесты нарезки проходят без правок ожиданий.

---

### Задача 4: Что брать в работу и когда годится пробный текст

**Файлы:**
- Создать: `src-tauri/src/early.rs`.
- Изменить: `src-tauri/src/lib.rs:1-13` — `mod early;`.
- Изменить: `src-tauri/src/transcription.rs` — `Transcriber` запоминает устройство.
- Тесты: `mod tests` в `early.rs` и `transcription.rs`.

**Связи:**
- Берёт у задачи 3: `EarlyCopy`, `AudioSegment::early`.
- Даёт задаче 5. В `early.rs`:

```rust
/// Closed phrases that may wait for the recogniser. One more stops listening, as before.
pub const WAITING_PHRASES: usize = 6;
pub enum Job { Phrase(AudioSegment), Early(EarlyCopy) }

/// Closed phrases in the order they were heard, and at most one early copy. No threads here.
#[derive(Default)]
pub struct Work { /* private */ }
impl Work {
    /// A closed phrase joins the queue. Err gives it back when `WAITING_PHRASES` already wait.
    /// An early copy of this very phrase that still waits is dropped: its text can no longer come in time.
    pub fn push_phrase(&mut self, phrase: AudioSegment) -> Result<(), AudioSegment>;
    /// The newest early copy replaces the one that waits. Never fails.
    pub fn offer_early(&mut self, copy: EarlyCopy);
    /// No more work will come. The phrases that wait are still handed out, the early copy is dropped.
    pub fn close(&mut self);
    /// Phrases first. An early copy goes only when no phrase waits, and is dropped instead once `now >= closes_at`.
    pub fn take(&mut self, now: Instant) -> Option<Job>;
    /// Closed, and every phrase is handed out.
    pub fn finished(&self) -> bool;
}

/// `Work` shared between the listening thread and the recogniser.
#[derive(Default)]
pub struct WorkQueue { /* Mutex<Work>, Condvar */ }
impl WorkQueue {
    pub fn push_phrase(&self, phrase: AudioSegment) -> Result<(), AudioSegment>;
    pub fn offer_early(&self, copy: EarlyCopy);
    pub fn close(&self);
    /// Waits for work. None once the queue is closed and its phrases are handed out.
    pub fn next(&self) -> Option<Job>;
}

/// The latest text of an early copy of each source, with the hint and the room language it was decoded with.
#[derive(Default)]
pub struct EarlyTexts { /* private: one slot for the microphone, one for the computer's sound */ }

/// What a closed phrase came to.
pub struct Heard {
    pub phrase: AudioSegment,
    pub result: Transcription,
    /// The text is the text of the early copy: Whisper was not called for the phrase.
    pub early_text: bool,
}

/// One step of the recogniser. An early copy only leaves its text in `texts`: Ok(None), nothing to show.
/// A closed phrase takes the text of its own early copy if the hint and the room language are still the same,
/// and is decoded by `transcribe` otherwise. A text is used once.
pub fn decode(job: Job, hint: &str, language: SpeechLanguage, texts: &mut EarlyTexts,
    transcribe: impl FnOnce(&[f32]) -> Result<Transcription, String>) -> Result<Option<Heard>, String>
```

  В `transcription.rs`:

```rust
fn runs_on_graphics_card(ready: &Value) -> bool   // ready["device"] == "cuda"
impl Transcriber {
    /// Whether the worker runs on the graphics card: only there a phrase is decoded ahead of its pause.
    pub fn on_graphics_card(&self) -> bool
}
```

  `Transcriber::new` запоминает ответ `receive("ready", …)`, который сейчас отбрасывает.

**Правила `EarlyTexts` внутри `decode`:** текст копии хранится по источнику копии, новый текст источника заменяет прежний. Готовая фраза получает текст, только если совпали источник и номер (`phrase.early`), а подсказка и язык комнаты равны тем, с которыми копия расшифрована. При совпавшем номере текст вынимается, годится он или нет. Фраза без номера или с другим номером чужой текст не трогает.

- [ ] **Шаг 1: Написать падающие тесты** в `early.rs`.

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn phrase(source: AudioSource, early: Option<u64>) -> AudioSegment {
        let now = Instant::now();
        AudioSegment { source, samples: vec![0.1; 6400], sample_rate: crate::audio::SAMPLE_RATE, started_at: now,
                       speech_end: now, ready_at: now, unreliable: false, early }
    }
    fn copy(id: u64, closes_at: Instant) -> EarlyCopy { EarlyCopy { id, source: AudioSource::System, samples: vec![0.2; 3200], closes_at } }
    fn text(text: &str) -> Transcription { Transcription { text: text.into(), seconds: 0.1, language: "ru".into() } }
    /// What `take` handed out: a phrase with the number it carries, or an early copy with its own number.
    fn kind(job: Option<Job>) -> Option<(&'static str, Option<u64>)> {
        job.map(|job| match job { Job::Phrase(phrase) => ("phrase", phrase.early), Job::Early(copy) => ("early", Some(copy.id)) })
    }
    #[test]
    fn closed_phrases_go_first_and_in_the_order_they_came() {
        let (mut work, now) = (Work::default(), Instant::now());
        work.push_phrase(phrase(AudioSource::System, None)).unwrap();
        work.offer_early(copy(7, now + Duration::from_millis(400)));
        work.push_phrase(phrase(AudioSource::Microphone, Some(3))).unwrap();
        assert_eq!(kind(work.take(now)), Some(("phrase", None)));
        assert_eq!(kind(work.take(now)), Some(("phrase", Some(3))));
        assert_eq!(kind(work.take(now)), Some(("early", Some(7))));
        assert_eq!(kind(work.take(now)), None);
    }
    #[test]
    fn the_newest_copy_replaces_the_one_that_waits() {
        let (mut work, now) = (Work::default(), Instant::now());
        work.offer_early(copy(1, now + Duration::from_millis(400)));
        work.offer_early(copy(2, now + Duration::from_millis(400)));
        assert_eq!(kind(work.take(now)), Some(("early", Some(2))));
        assert_eq!(kind(work.take(now)), None);
    }
    #[test]
    fn a_copy_is_not_decoded_once_the_pause_of_its_phrase_has_run_out() {
        let (mut work, now) = (Work::default(), Instant::now());
        work.offer_early(copy(1, now + Duration::from_millis(400)));
        // By then the phrase has closed or gone on: either way the copy is of no use.
        assert_eq!(kind(work.take(now + Duration::from_millis(400))), None);
        assert_eq!(kind(work.take(now)), None, "a stale copy is dropped, not kept for later");
    }
    #[test]
    fn a_closed_phrase_drops_only_its_own_waiting_copy() {
        let (mut work, now) = (Work::default(), Instant::now());
        work.offer_early(copy(7, now + Duration::from_millis(400)));
        work.push_phrase(phrase(AudioSource::System, Some(7))).unwrap();
        assert_eq!(kind(work.take(now)), Some(("phrase", Some(7))));
        assert_eq!(kind(work.take(now)), None);
        work.offer_early(copy(8, now + Duration::from_millis(400)));
        work.push_phrase(phrase(AudioSource::Microphone, None)).unwrap();
        assert_eq!(kind(work.take(now)), Some(("phrase", None)));
        assert_eq!(kind(work.take(now)), Some(("early", Some(8))));
    }
    #[test]
    fn the_seventh_waiting_phrase_is_refused_and_copies_do_not_count() {
        let (mut work, now) = (Work::default(), Instant::now());
        work.offer_early(copy(1, now + Duration::from_millis(400)));
        for _ in 0..WAITING_PHRASES { work.push_phrase(phrase(AudioSource::System, None)).unwrap(); }
        assert!(work.push_phrase(phrase(AudioSource::System, None)).is_err());
        assert_eq!(kind(work.take(now)), Some(("phrase", None)));
        work.push_phrase(phrase(AudioSource::System, None)).unwrap();
    }
    #[test]
    fn after_closing_the_phrases_still_come_out_and_the_copy_does_not() {
        let (mut work, now) = (Work::default(), Instant::now());
        work.push_phrase(phrase(AudioSource::System, None)).unwrap();
        work.offer_early(copy(1, now + Duration::from_millis(400)));
        work.close();
        assert!(!work.finished());
        assert_eq!(kind(work.take(now)), Some(("phrase", None)));
        assert_eq!(kind(work.take(now)), None);
        assert!(work.finished());
    }
    #[test]
    fn the_recogniser_waits_for_work_and_ends_when_listening_ends() {
        let queue = std::sync::Arc::new(WorkQueue::default());
        let worker = { let queue = queue.clone(); std::thread::spawn(move || (kind(queue.next()), kind(queue.next()))) };
        std::thread::sleep(Duration::from_millis(50));
        queue.push_phrase(phrase(AudioSource::System, None)).unwrap();
        queue.close();
        assert_eq!(worker.join().unwrap(), (Some(("phrase", None)), None));
    }
    #[test]
    fn the_text_of_an_early_copy_serves_its_closed_phrase_without_whisper() {
        let (mut texts, now, mut calls) = (EarlyTexts::default(), Instant::now(), 0);
        // The copy only leaves its text behind: nothing to show yet.
        let early = decode(Job::Early(copy(7, now)), "SSR", SpeechLanguage::Ru, &mut texts, |samples| { calls += 1; assert_eq!(samples.len(), 3200); Ok(text("Привет")) });
        assert!(early.unwrap().is_none());
        let heard = decode(Job::Phrase(phrase(AudioSource::System, Some(7))), "SSR", SpeechLanguage::Ru, &mut texts, |_| { calls += 1; Ok(text("Whisper again")) }).unwrap().unwrap();
        assert_eq!((heard.result.text.as_str(), heard.early_text, calls), ("Привет", true, 1));
        // The text is used once.
        let again = decode(Job::Phrase(phrase(AudioSource::System, Some(7))), "SSR", SpeechLanguage::Ru, &mut texts, |_| Ok(text("Заново"))).unwrap().unwrap();
        assert_eq!((again.result.text.as_str(), again.early_text), ("Заново", false));
    }
    #[test]
    fn an_early_text_is_refused_when_anything_it_was_decoded_with_has_changed() {
        // (the number the phrase carries, its source, the hint, the room language)
        let cases = [(Some(8), AudioSource::System, "SSR", SpeechLanguage::Ru),      // the copy of another phrase
                     (None, AudioSource::System, "SSR", SpeechLanguage::Ru),         // the copy was cancelled
                     (Some(7), AudioSource::Microphone, "SSR", SpeechLanguage::Ru),  // the other source
                     (Some(7), AudioSource::System, "SSR, спринт", SpeechLanguage::Ru),
                     (Some(7), AudioSource::System, "SSR", SpeechLanguage::RuEn)];
        for (early, source, hint, language) in cases {
            let mut texts = EarlyTexts::default();
            decode(Job::Early(copy(7, Instant::now())), "SSR", SpeechLanguage::Ru, &mut texts, |_| Ok(text("Пробный"))).unwrap();
            let heard = decode(Job::Phrase(phrase(source, early)), hint, language, &mut texts, |_| Ok(text("Обычный"))).unwrap().unwrap();
            assert_eq!((heard.result.text.as_str(), heard.early_text), ("Обычный", false), "{early:?} {source:?} {hint} {language:?}");
        }
    }
    #[test]
    fn each_source_keeps_its_own_early_text() {
        let mut texts = EarlyTexts::default();
        let microphone = EarlyCopy { source: AudioSource::Microphone, ..copy(2, Instant::now()) };
        decode(Job::Early(copy(1, Instant::now())), "", SpeechLanguage::Ru, &mut texts, |_| Ok(text("Собеседник"))).unwrap();
        decode(Job::Early(microphone), "", SpeechLanguage::Ru, &mut texts, |_| Ok(text("Я"))).unwrap();
        let heard = decode(Job::Phrase(phrase(AudioSource::System, Some(1))), "", SpeechLanguage::Ru, &mut texts, |_| Ok(text("Whisper"))).unwrap().unwrap();
        assert_eq!((heard.result.text.as_str(), heard.early_text), ("Собеседник", true));
    }
    #[test]
    fn a_whisper_failure_on_a_copy_is_a_failure_like_on_a_phrase() {
        for job in [Job::Early(copy(1, Instant::now())), Job::Phrase(phrase(AudioSource::System, None))] {
            let result = decode(job, "", SpeechLanguage::Ru, &mut EarlyTexts::default(), |_| Err("Локальный Whisper: сбой".to_string()));
            assert_eq!(result.err().as_deref(), Some("Локальный Whisper: сбой"));
        }
    }
}
```

В `mod tests` файла `transcription.rs`:

```rust
#[test]
fn the_worker_tells_whether_it_runs_on_the_graphics_card() {
    assert!(runs_on_graphics_card(&json!({"type":"ready","engine":"faster-whisper","device":"cuda","model":"auto"})));
    assert!(!runs_on_graphics_card(&json!({"type":"ready","device":"cpu"})));
    assert!(!runs_on_graphics_card(&json!({"type":"ready"})));
}
```

- [ ] **Шаг 2: Запустить и увидеть падение.** `... test --lib early:: --quiet`. Ожидание: ошибки компиляции — нет `Work`, `WorkQueue`, `EarlyTexts`, `decode`, `runs_on_graphics_card`.

- [ ] **Шаг 3: Написать `early.rs` и правки `transcription.rs`** по «Связям» и правилам задачи. `WorkQueue::next` ждёт на `Condvar`: берёт `take(Instant::now())`, при `None` и `finished()` возвращает `None`, иначе ждёт сигнала. `push_phrase`, `offer_early` и `close` будят ждущего.

- [ ] **Шаг 4: Запустить все тесты Rust.** Ожидание: `test result: ok`. Предупреждения о неиспользуемом коде в `early.rs` уйдут в задаче 5.

---

### Задача 5: Поток распознавания, устройство и диагностика

**Файлы:**
- Изменить: `src-tauri/src/lib.rs` — `start_listening`.
- Изменить: `src-tauri/src/audio.rs:231` — `audio_diagnostic` становится `pub(crate)`.

**Связи:**
- Берёт у задачи 2: `RoomSession::add_speech_shown`.
- Берёт у задачи 3: `start_capture(…, early_copies)`, `AudioEvent::Early`.
- Берёт у задачи 4: `early::{WorkQueue, EarlyTexts, Heard, decode}`, `Transcriber::on_graphics_card`.
- Даёт задаче 6: готовое поведение и строки диагностики.

Тестов у задачи нет: здесь только потоки и связь с окном, а решения проверены в задачах 2–4. Проверка — полный прогон тестов и задача 6.

- [ ] **Шаг 1: Передать нарезке, где идёт расшифровка.** Перед `audio::start_capture`: `let early_copies = this.transcriber.lock().unwrap().as_ref().is_some_and(Transcriber::on_graphics_card);`. Вызов становится `audio::start_capture(mic, system, early_copies)`. Во время расшифровки рабочий процесс не меняется: `update_settings` это запрещает.

- [ ] **Шаг 2: Заменить очередь фраз.** Вместо `sync_channel::<audio::AudioSegment>(6)` — `let queue = Arc::new(early::WorkQueue::default());`, копия `Arc` уходит в поток распознавания. В цикле событий звука:

```rust
audio::AudioEvent::Segment(segment) => {
    // Проверки segment.sample_rate и ready_at остаются как есть.
    if queue.push_phrase(segment).is_err() {
        *failure.lock().unwrap() = Some("Распознавание не успевает за звуком. Слушание остановлено.".into()); session.stop.request_stop();
    }
}
audio::AudioEvent::Early(copy) => { if !this.closing.load(Ordering::Acquire) { queue.offer_early(copy); } }
```

После цикла `drop(segments)` заменяется на `queue.close()`. Порядок прежний: `session.join()`, закрыть очередь, `decoder.join()`.

- [ ] **Шаг 3: Переписать поток распознавания.** Блок показа и записи — из задачи 2, без изменений по смыслу.

```rust
let decoder = std::thread::spawn(move || {
    let mut texts = early::EarlyTexts::default();
    while let Some(job) = decoder_queue.next() {
        if decoder_this.closing.load(Ordering::Acquire) || decoder_failure.lock().unwrap().is_some() { continue; }
        let hint = decoder_this.view.lock().unwrap().settings.whisper_hint.clone();
        // The language is read for each phrase: the room may change it while listening.
        let language = decoder_this.session.lock().unwrap().room.as_ref().map(|room| room.language).unwrap_or_default();
        let heard = early::decode(job, &hint, language, &mut texts, |samples| {
            decoder_this.transcriber.lock().unwrap().as_mut().ok_or_else(|| "Распознавание закрыто".to_string())
                .and_then(|engine| engine.transcribe(samples, &hint, language))
        });
        let heard = match heard {
            Ok(Some(heard)) => heard,
            // An early copy: its text waits for the phrase and is shown nowhere.
            Ok(None) => continue,
            Err(error) => {
                decoder_this.view.lock().unwrap().audio_ready = false;
                *decoder_failure.lock().unwrap() = Some(error);
                decoder_stop.request_stop();
                continue;
            }
        };
        let mut shown_after = None;
        if !heard.result.text.trim().is_empty() {
            // Блок задачи 2: source и text берутся из heard.phrase и heard.result,
            // а в `shown` после emit добавляется shown_after = Some(heard.phrase.speech_end.elapsed()).
        }
        // Шаг 4: строка диагностики.
    }
});
```

- [ ] **Шаг 4: Диагностика.** В конце каждого прохода с готовой фразой — одна строка. Текста фразы в ней нет.

```rust
audio::audio_diagnostic(serde_json::json!({"pid": std::process::id(), "phrase": {
    "source": heard.phrase.source, "seconds": heard.phrase.samples.len() as f64 / audio::SAMPLE_RATE as f64,
    "early_copy": heard.phrase.early.is_some(), "early_text": heard.early_text,
    "shown_after_ms": shown_after.map(|after: std::time::Duration| after.as_secs_f64() * 1000.0)}}));
```

`shown_after_ms` равно `null`, если фраза не показана: пустой текст или отражение чужого источника.

- [ ] **Шаг 5: Запустить все тесты Rust и сборку.** Тесты: `test result: ok`. Затем `cd src-tauri; & "$env:USERPROFILE\.cargo\bin\cargo.exe" build --lib` → без новых предупреждений; предупреждений о неиспользуемом коде в `early.rs` нет.

---

### Задача 6: Настоящий Whisper, Linux, README и собранное приложение

**Файлы:**
- Изменить: `src-tauri/src/transcription.rs` — игнорируемый тест и общий помощник двух таких тестов.
- Изменить: `README.md` — раздел «Качество расшифровки» и абзац о проверках в конце.
- Создать вне git: `artifacts/real-app-check/speech-speed/early/live-check.mjs`.

**Связи:**
- Берёт у задачи 1: `speech-ru.f32`, `RealModelTests`.
- Берёт у задачи 3: `split_phrases_with_copies`.
- Берёт у задачи 5: строки диагностики с ключом `phrase`.

- [ ] **Шаг 1: Написать тест «пробный текст против обычного»** в `transcription.rs`. Общее начало с тестом `a_recording_goes_through_phrase_splitting_and_whisper` (чтение переменных, запуск и прогрев Whisper, язык) вынести в помощник `fn real_whisper() -> (Transcriber, Vec<f32>, String, SpeechLanguage)`: Whisper, запись, подсказка, язык.

```rust
#[test]
#[ignore = "Runs the real Whisper worker on the recording of WWT_TEST_SPEECH_F32, which must hold a phrase shorter than 5 s with a second of silence around it. The variables are those of a_recording_goes_through_phrase_splitting_and_whisper."]
fn an_early_copy_reads_as_its_closed_phrase() {
    let (mut whisper, samples, hint, language) = real_whisper();
    // Capitals and punctuation may differ between two runs of Whisper; the words may not.
    let words = |text: &str| text.to_lowercase().chars().filter(|letter| letter.is_alphanumeric() || letter.is_whitespace())
        .collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    let mut compared = 0;
    for (phrase, copy) in crate::audio::split_phrases_with_copies(&samples) {
        let Some(copy) = copy else { continue };
        let early = whisper.transcribe(&copy, &hint, language).unwrap();
        let closed = whisper.transcribe(&phrase, &hint, language).unwrap();
        println!("EARLY {:.2} s | {} || CLOSED {:.2} s | {}", early.seconds, early.text, closed.seconds, closed.text);
        assert_eq!(words(&early.text), words(&closed.text));
        compared += 1;
    }
    assert!(compared > 0, "No phrase of the recording closed with an early copy");
}
```

- [ ] **Шаг 2: Запустить проверки на настоящей модели, на видеокарте.** С переменными из общих требований:
  - `cd src-tauri; & "$env:USERPROFILE\.cargo\bin\cargo.exe" test --lib -- --ignored --nocapture an_early_copy_reads a_recording_goes_through` → оба теста проходят; в выводе строки `EARLY … || CLOSED …` с одинаковыми словами.
  - `cd src-tauri\resources; C:\Python314\python.exe -X utf8 -m unittest -v test_whisper_worker.RealModelTests` → `OK`.
  - Вывод обоих запусков сохранить в `artifacts/real-app-check/speech-speed/early/` и привести числа в отчёте.

- [ ] **Шаг 3: Проверить Linux.** Команда Linux из общих требований. Ожидание: тесты Rust и Python проходят. Под Linux нет копий и меняется только поведение задач 1 и 2.

- [ ] **Шаг 4: Дополнить README.** В разделе «Качество расшифровки» после пункта «Длинная речь» добавить пункт:

```markdown
- **Скорость на видеокарте.** Приложение не ждёт конца паузы: через четверть секунды тишины оно начинает расшифровывать фразу на пробу. Если человек так и не заговорил, готовый текст появляется сразу, на 0,15–0,25 с раньше обычного. Если заговорил, проба выбрасывается, и фраза идёт как обычно. При неровном шуме в паузе (стук клавиш, музыка) проба не делается.
```

  В конец пункта «Заевшие повторы» добавить: «Заевшая фраза не задерживает остальные: длина её текста ограничена длиной самой фразы.»

  В последний абзац README, после слов о тесте `a_recording_goes_through_phrase_splitting_and_whisper`, добавить: «Тест `an_early_copy_reads_as_its_closed_phrase` с теми же переменными сравнивает пробную расшифровку с обычной. Тесты `RealModelTests` в `test_whisper_worker.py` с переменными `WWT_TEST_SPEECH_F32` и `WWT_TEST_CUDA` проверяют предел длины текста на настоящей модели.»

- [ ] **Шаг 5: Полный прогон.** Команды Rust и Python из общих требований. Ожидание: `test result: ok` и `OK`.

- [ ] **Шаг 6: Проверка в собранном приложении. Только с согласия пользователя.** Она проигрывает около минуты речи через устройство вывода и требует, чтобы приложение пользователя было закрыто (процессы `while-we-talk.exe` и `WhileWeTalk.exe`).
  1. Сборка из Bash: `powershell.exe -NoProfile -ExecutionPolicy Bypass -File Build.ps1 > artifacts/real-app-check/last-build.log 2>&1` → `desktop-dist\WhileWeTalk.exe` со свежим временем. Пока идёт сборка, файлы в `src/` не править.
  2. Сценарий `live-check.mjs` по образцу `artifacts/real-app-check/audit.mjs`:
     - запускает сборку с переменной `SOBESEDNIK_AUDIO_DIAGNOSTICS=1` и отладочным портом WebView2;
     - работает только в комнате, которую создал сам;
     - на время проверки оставляет включённым только «Звук компьютера»: микрофон пользователя в комнату не пишется;
     - при любом выходе возвращает `settings.json`;
     - начинает расшифровку и проигрывает один WAV: фразы из `early/tts` и запись `speech-lang/tts3/ru_repeat.wav`, между ними по 1,2 с тишины, в начале 1 с тишины. Один файл нужен, чтобы звук шёл без разрывов, как в звонке;
     - останавливает расшифровку и читает из `%TEMP%\sobesednik-audio-diagnostics.jsonl` строки с ключом `phrase`, добавленные за этот запуск.
  3. Ожидание:
     - у фраз короче 5 с с `early_text: true` значение `shown_after_ms` лежит в пределах 660–720;
     - у фраз с `early_text: false` оно не больше прежних 800–950;
     - в комнате сценария каждая фраза одна, порядок верный;
     - фраза с настоящими повторами выглядит как раньше: три повтора и многоточие.
  4. Таблицу по фразам сохранить в `artifacts/real-app-check/speech-speed/early/live-check-<дата>.txt` и привести в отчёте. Если пользователь проверку не разрешил, написать в отчёте прямо: в собранном приложении не проверено.
