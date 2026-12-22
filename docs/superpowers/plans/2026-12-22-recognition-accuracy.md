# Точность расшифровки: тихая речь, окончания фраз, словарь разговора — план работ

> **Для исполнителя:** обязательный навык — superpowers:subagent-driven-development или superpowers:executing-plans. Шаги отмечаются флажками (`- [ ]`).

**Цель:** тихая речь не обрывается посреди слов, микрофон после громкого голоса не ловит шорохи, Whisper меньше выдумывает на шуме, у каждой комнаты свой список имён и терминов.

**Устройство:** Нарезка (`Segmenter` в `audio.rs`) меряет фон своего источника и удерживает открытую фразу, пока тихий звук заметно выше фона; удержанный звук идёт в счёт голоса, только если к концу фразы он стих. Микрофон после 0,2 с уверенного голоса 120 с режется по правилам 0.8.0. Рабочий процесс `whisper_worker.py` отбрасывает дежурную фразу, когда звук не похож на язык комнаты, и повторяет с отметками времени фразу, оборванную на запятой. Словарь комнаты — поле `terms` в `RoomPrep`; перед каждой фразой он складывается с общим списком из настроек.

**Технологии:** Rust (Tauri 2, serde), Python 3 (faster-whisper 1.2.1, numpy, unittest), TypeScript и React, Playwright.

**Замысел:** `docs/superpowers/specs/2026-12-22-recognition-accuracy-design.md`. Исполнитель читает его вместе с планом. Раздел «Чего нельзя допустить» — часть требований к каждой задаче.

## Общие требования

- В плане нет шагов коммита. Исполнитель не запускает `git commit` и `git push`: коммит делается только по отдельной просьбе пользователя.
- Работа идёт в основной папке проекта на ветке `main` (решение пользователя). В той же папке может работать другая сессия. Менять только файлы, названные в задачах. Перед каждым прогоном тестов смотреть `git status`: чужие правки не трогать и не откатывать.
- Номер версии не меняется. Выпуска нет.
- Задачи идут по порядку. Что задача берёт у соседей, написано в её «Связях».
- Все прежние тесты проходят. В тестах нарезки (`audio.rs`) ожидания не меняются. В остальных прежних тестах меняются только литералы `RoomPrep` (новое поле) и то, что названо в задачах.
- После уверенного голоса (блок от 0,012) фразу ничто не удерживает: она заканчивается по правилам 0.9.0.
- Числа из замысла:
  - фон источника — самые тихие 100 мс за последние 3 с (30 кусков по 100 мс), куски со средней мощностью не выше `1e-10` (цифровая тишина) не считаются;
  - блок удерживает фразу, если он не тише каждой из трёх границ: `0.0003`, `3 ×` фон, `0.33 ×` средняя громкость голосовых блоков фразы;
  - удержанные блоки идут в счёт 0,2 с голоса, если последние 0,2 с фразы не громче `0.5 ×` средней громкости удержанных блоков; время без пакетов — тишина;
  - память микрофона: 0,2 с блоков от 0,012 в одной фразе, 120 с после последнего такого блока;
  - граница вероятности языка для дежурной фразы — `0.7`; повтор с отметками времени — текст кончается запятой и слов меньше `1.4` на секунду звука;
  - словарь комнаты — до 400 знаков.
- Текст словаря не пишется ни в журнал, ни в диагностику.
- Репозиторий открыт всем. В код, тесты и документы не попадают имена людей и пути вида `C:\Users\<имя>`.
- Комментарии в коде — по-английски, как в остальном коде. Тексты для пользователя — по-русски.
- Команды проверки, PowerShell, из корня проекта:
  - Rust: `cd src-tauri; & "$env:USERPROFILE\.cargo\bin\cargo.exe" test --lib --quiet` → `test result: ok`, ни одного `FAILED`. Один модуль: добавить имя, например `... test --lib audio:: --quiet`. В Bash сначала `export PATH="$HOME/.cargo/bin:$PATH"`.
  - Python: `cd src-tauri\resources; C:\Python314\python.exe -X utf8 -m unittest test_whisper_worker` → `OK`.
  - Node: `node --test (Get-ChildItem src\*.test.mjs).FullName` → `fail 0`.
  - Типы: `npx tsc --noEmit -p .` → пустой вывод.
  - Браузер: в одном окне `npm run dev -- --port 1421 --strictPort`, в другом `cd tools/browser-check; npx playwright test` → все `passed`.
  - Linux: `wsl.exe -d Ubuntu-22.04 -- bash /mnt/d/projects/voice-assistant-rust/artifacts/real-app-check/linux-check-parallel.sh`, через инструмент PowerShell, в фоне → тесты Rust и Python проходят.

## На что смотреть при проверке

Случаи, которые замысел подразумевает, но в его списке проверок их нет. Тест на каждый стоит в задаче, которой принадлежит код.

1. **Звук компьютера замолчал и вернулся.** Пакетов не было дольше 100 мс, до этого играла громкая музыка. Тихое слово после возврата должно дойти до Whisper: фон прежнего звука забыт (задача 1, тест `the_background_is_measured_anew_after_a_gap_in_the_stream`).
2. **Дежурная фраза внутри настоящей речи.** «Thank you, see you tomorrow.» при любой вероятности языка остаётся в тексте, и лишней проверки языка нет (задача 3).
3. **В смешанной комнате модель не сообщила вероятности языков.** Правило дежурных фраз не падает и проверяет язык само (задача 3).
4. **Словарь из одних запятых и пустых строк; два словаря по 400 знаков из смайликов.** Подсказка пуста и в запрос не попадает; самая длинная подсказка помещается в заголовок запроса 4096 байт (задача 5).
5. **Черновик подготовки, сохранённый окном до появления поля.** Читается, словарь в нём пуст (задача 6).

---

### Task 1: Нарезка — фон источника, удержание фразы, счёт тихого звука

**Файлы:**
- Изменить: `src-tauri/src/audio.rs` (нарезка и её тесты)
- Изменить: `README.md` (пункт «Тихая речь» в разделе «Качество расшифровки»)

**Связи:**
- Берёт: ничего.
- Даёт задаче 2: поля `Segmenter` `clear_frames: usize`, `confident_until: Option<Instant>` (пока не читаются), порядок вычислений в `push`. Даёт задаче 7: поведение нарезки, которое сверяется с пробной.

Новое в `audio.rs`:

```rust
const HOLD_FLOOR_RISE: f32 = 3.0;
const HOLD_VOICE_PART: f32 = 0.33;
const HELD_END_PART: f32 = 0.5;
const FLOOR_CHUNK_FRAMES: usize = SAMPLE_RATE as usize / 10;
const FLOOR_CHUNKS: usize = 30;
const DIGITAL_SILENCE_POWER: f32 = 1e-10;

/// The background of a stream: its quietest 100 ms among the last three seconds that hold any signal.
#[derive(Default)]
struct Floor { chunks: VecDeque<f32>, energy: f32, frames: usize }
impl Floor {
    /// Takes a block in. Every FLOOR_CHUNK_FRAMES frames close a chunk: its mean power. FLOOR_CHUNKS chunks are kept.
    fn push(&mut self, level: f32, frames: usize);
    /// None before the first chunk. 0.0 when every chunk is digital silence.
    fn level(&self) -> Option<f32>;
}
```

`AudioBlock` получает поле `held: bool`. `Segmenter` — поля `floor: Floor`, `voiced_level: f32` (сумма «громкость × кадры» голосовых блоков), `held_frames: usize`, `held_level: f32` (то же для удержанных), `clear_frames: usize` (кадры блоков от `CLEAR_VOICE`), `confident_until: Option<Instant>`.

Порядок в `push` для каждого блока (остальное как было):

```
gap > 100 ms with no open phrase  → также self.floor = Floor::default()
floor = self.floor.level();  self.floor.push(level, block.len())
voiced, usual                    → как сейчас
voice = voiced_level / voiced_frames            (0 без голосовых блоков)
held  = !voiced && !self.clear_voice && !self.samples.is_empty() && voice > 0
        && floor.is_some_and(|f| level >= QUIET_VOICE_THRESHOLD.max(HOLD_FLOOR_RISE * f).max(HOLD_VOICE_PART * voice))
блок в фразе: voiced → voiced_frames, voiced_level, last_voice
              held   → held_frames, held_level, last_voice
              level >= CLEAR_VOICE → clear_frames
self.weigh(voiced || held)
```

```rust
/// The frames that count towards the 200 ms a phrase needs: the voiced ones, and the held ones once the sound has
/// come down: the last 200 ms before `now` are no louder than HELD_END_PART of the held sound. Time without
/// packets is silence.
fn counted(&self, now: Instant) -> usize;
```

`flush(ready_at)` и `early_copy(now)` берут `counted` вместо `voiced_frames` (в `flush` — до очистки блоков). `split_at_quietest` пересчитывает по блокам остатка все пять счётчиков, а `last_voice` двигают и голосовые, и удержанные блоки. `begin_anew` и `flush` обнуляют счётчики. `discontinuity` забывает фон.

- [ ] **Шаг 1: Написать тесты, которые сейчас не проходят.** В `mod tests`, рядом с `live`:

```rust
/// Feeds stretches of (level, ms) in 10 ms packets from `t`. Returns the phrases and the moment after the last packet.
fn play(s: &mut Segmenter, t: Instant, stretches: &[(f32, u64)]) -> (Vec<AudioSegment>, Instant) {
    let (mut phrases, mut copies, mut at) = (vec![], vec![], t);
    for &(level, ms) in stretches { live(s, level, ms, 10, at, &mut phrases, &mut copies); at += Duration::from_millis(ms); }
    (phrases, at)
}
#[test]
fn quiet_speech_without_sharp_syllables_stays_one_phrase() {
    // Only the first 130 ms rise above the recent level: 0.9.0 closed the phrase inside the words and dropped it.
    for packet in [10, 20] {
        let mut s = Segmenter::new(AudioSource::System);
        let (mut phrases, mut copies, t) = (vec![], vec![], Instant::now());
        let mut at = t;
        for (level, ms) in [(0.0001, 1000), (0.002, 300), (0.001, 900), (0.0001, 800)] {
            live(&mut s, level, ms, packet, at, &mut phrases, &mut copies);
            at += Duration::from_millis(ms);
        }
        assert_eq!(phrases.len(), 1, "{packet} ms packets");
        assert_eq!(phrases[0].speech_end, t + Duration::from_millis(2200));
        assert_eq!(phrases[0].samples.iter().filter(|v| **v > 0.0005).count(), 19_200);
    }
}
#[test]
fn a_quiet_word_reaches_the_recogniser() {
    // 120 ms of the word rise above the recent level: too little for a phrase in 0.9.0.
    let (mut s, t) = (Segmenter::new(AudioSource::System), Instant::now());
    let (phrases, _) = play(&mut s, t, &[(0.0001, 1000), (0.0008, 400), (0.0001, 800)]);
    assert_eq!(phrases.len(), 1);
    assert_eq!(phrases[0].speech_end, t + Duration::from_millis(1400));
    assert_eq!(phrases[0].samples.iter().filter(|v| **v == 0.0008).count(), 6400);
}
#[test]
fn a_sound_holds_the_phrase_only_from_a_third_of_its_voice() {
    // (level after the voice, when the speech of the phrase ends)
    for (after, end_ms) in [(0.001, 1500), (0.002, 3500)] {
        let (mut s, t) = (Segmenter::new(AudioSource::System), Instant::now());
        let (phrases, _) = play(&mut s, t, &[(0.0001, 1000), (0.004, 500), (after, 2000), (0.0001, 800)]);
        assert_eq!(phrases.len(), 1, "{after}");
        assert_eq!(phrases[0].speech_end, t + Duration::from_millis(end_ms), "{after}");
    }
}
#[test]
fn in_a_noisy_room_the_sound_must_stand_three_times_above_the_noise() {
    // The same sound after the same voice: above a third of the voice, but under three levels of a noisy room.
    for (room, end_ms) in [(0.0005, 1500), (0.0001, 2500)] {
        let (mut s, t) = (Segmenter::new(AudioSource::Microphone), Instant::now());
        let (phrases, _) = play(&mut s, t, &[(room, 1000), (0.004, 500), (0.0014, 1000), (room, 800)]);
        assert_eq!((phrases.len(), phrases[0].speech_end), (1, t + Duration::from_millis(end_ms)), "room {room}");
    }
}
#[test]
fn steady_noise_that_never_comes_down_is_not_a_phrase() {
    // A fan switches on. Its sound holds the phrase until it is the background itself, but it never counts as voice.
    let (mut s, t) = (Segmenter::new(AudioSource::Microphone), Instant::now());
    let (phrases, at) = play(&mut s, t, &[(0.0001, 1000), (0.0006, 8000)]);
    assert!(phrases.is_empty() && s.flush(at).is_none());
}
#[test]
fn digital_silence_is_not_the_background() {
    // A recording starts after silence and brings its own noise. Were silence the background, that noise
    // (above a third of the voice) would hold the phrase.
    let (mut s, t) = (Segmenter::new(AudioSource::System), Instant::now());
    let (phrases, _) = play(&mut s, t, &[(0.0, 1000), (0.0013, 400), (0.0035, 500), (0.0013, 2000)]);
    assert_eq!((phrases.len(), phrases[0].speech_end), (1, t + Duration::from_millis(1900)));
}
#[test]
fn after_a_clear_voice_nothing_holds_the_phrase() {
    // (a 20 ms peak of clear voice inside the word, when the speech of the phrase ends)
    for (peak, end_ms) in [(true, 1500), (false, 2500)] {
        let (mut s, t) = (Segmenter::new(AudioSource::System), Instant::now());
        let word = if peak { vec![(0.004, 480), (0.02, 20)] } else { vec![(0.004, 500)] };
        let stretches = [vec![(0.0001, 1000)], word, vec![(0.002, 1000), (0.0001, 800)]].concat();
        let (phrases, _) = play(&mut s, t, &stretches);
        assert_eq!((phrases.len(), phrases[0].speech_end), (1, t + Duration::from_millis(end_ms)), "peak {peak}");
    }
}
#[test]
fn a_quiet_word_before_a_silence_without_packets_reaches_the_recogniser() {
    let (mut s, t) = (Segmenter::new(AudioSource::System), Instant::now());
    let (phrases, end) = play(&mut s, t, &[(0.0001, 1000), (0.0008, 400)]);
    assert!(phrases.is_empty() && s.expire(end + Duration::from_millis(640)).is_none());
    assert_eq!(s.expire(end + Duration::from_millis(650)).unwrap().samples.len(), 9600);
}
#[test]
fn stopping_after_a_quiet_word_keeps_it_and_starts_the_count_anew() {
    let (mut s, t) = (Segmenter::new(AudioSource::System), Instant::now());
    let (_, at) = play(&mut s, t, &[(0.0001, 1000), (0.0008, 400), (0.0001, 300)]);
    assert!(s.flush(at).is_some());
    assert_eq!((s.voiced_frames, s.held_frames, s.clear_frames), (0, 0, 0));
    assert_eq!((s.voiced_level, s.held_level), (0.0, 0.0));
}
#[test]
fn a_forced_split_counts_the_held_sound_of_the_remainder() {
    // Quiet speech with breaths of 150 ms, too short to close a phrase, for more than 20 s.
    let (mut s, t) = (Segmenter::new(AudioSource::System), Instant::now());
    let mut stretches = vec![(0.0001, 1000), (0.004, 300)];
    for _ in 0..38 { stretches.extend([(0.002, 400), (0.0001, 150)]); }
    stretches.push((0.0001, 800));
    let (mut phrases, mut copies, mut at, mut checked) = (vec![], vec![], t, false);
    for (level, ms) in stretches {
        live(&mut s, level, ms, 10, at, &mut phrases, &mut copies);
        at += Duration::from_millis(ms);
        if phrases.len() == 1 && !checked {
            checked = true;
            let sum = |kept: fn(&AudioBlock) -> bool| s.blocks.iter().filter(|block| kept(block)).map(|block| block.frames).sum::<usize>();
            assert_eq!((s.voiced_frames, s.held_frames), (sum(|block| block.voiced), sum(|block| block.held)));
            assert!(s.held_frames > 0);
        }
    }
    // From 200 ms before the voice to 650 ms after the last quiet stretch: no sample is dropped.
    assert_eq!((phrases.len(), phrases.iter().map(|p| p.samples.len()).sum::<usize>()), (2, 350_400));
}
#[test]
fn the_background_is_measured_anew_after_a_gap_in_the_stream() {
    // Loud steady sound, then no packets for two seconds. The quiet word after the gap is weighed against
    // the sound around it, not against what played before.
    let (mut s, t) = (Segmenter::new(AudioSource::System), Instant::now());
    let (phrases, _) = play(&mut s, t, &[(0.002, 3500)]);
    assert!(phrases.is_empty());
    let (phrases, _) = play(&mut s, t + Duration::from_millis(5500), &[(0.0001, 100), (0.0008, 400), (0.0, 800)]);
    assert_eq!((phrases.len(), phrases[0].speech_end), (1, t + Duration::from_millis(6000)));
}
```

- [ ] **Шаг 2: Запустить `... test --lib audio:: --quiet`.** Ожидание: не собирается из-за полей `held_frames`, `held`, `clear_frames`, `voiced_level`, `held_level`. Временно убрать два теста с этими полями и убедиться, что из остальных не проходят (по утверждению, не по сборке): `quiet_speech_without_sharp_syllables_stays_one_phrase`, `a_quiet_word_reaches_the_recogniser`, строка `0.002` в `a_sound_holds_…`, строка `0.0001` в `in_a_noisy_room_…`, строка без пика в `after_a_clear_voice_…`, `a_quiet_word_before_a_silence_without_packets_…`, `the_background_is_measured_anew_…`. Тесты `steady_noise_…` и `digital_silence_…` проходят и до правки: они сторожат границы правила. Вернуть убранные тесты.
- [ ] **Шаг 3: Сделать правку** по описанию выше.
- [ ] **Шаг 4: Запустить `... test --lib audio:: --quiet`.** Ожидание: все тесты модуля проходят, прежние — без правок ожиданий.
- [ ] **Шаг 5: Переписать пункт «Тихая речь» в `README.md`:** тихая фраза не обрывается посреди слов, пока звук заметно выше фона источника; пауза в конце прежняя; фраза с громким голосом режется как раньше; ровный шум, который включился и не стихает, фразой не становится; тихая фраза может появиться позже, когда после слов ещё звучит фон.
- [ ] **Шаг 6: Запустить все тесты Rust.** Ожидание: `test result: ok`.

### Task 2: Нарезка — память об уверенном голосе на микрофоне

**Файлы:**
- Изменить: `src-tauri/src/audio.rs`
- Изменить: `README.md` (тот же пункт «Тихая речь»: одно предложение о микрофоне)

**Связи:**
- Берёт у задачи 1: `clear_frames`, `confident_until`, порядок вычислений в `push`.
- Даёт задаче 7: поведение микрофона, которое сверяется с пробной нарезкой с параметром `confident 120`.

```rust
/// A microphone that heard this much clear voice in one phrase…
const CONFIDENT_FRAMES: usize = SAMPLE_RATE as usize / 5;
/// …keeps the rules of 0.8.0 this long after its last clear block: faint sounds there are rustle and residue.
const CONFIDENT_FOR: Duration = Duration::from_secs(120);
```

В `push`: `confident = self.source == AudioSource::Microphone && self.confident_until.is_some_and(|until| now < until)`. При `confident` блок считается голосом по обычным порогам (`USUAL_VOICE_THRESHOLD`, `USUAL_RISE`), удержания нет. Когда блок от `CLEAR_VOICE` довёл `clear_frames` фразы до `CONFIDENT_FRAMES` или дальше, `confident_until = конец блока + CONFIDENT_FOR`.

- [ ] **Шаг 1: Написать тесты.**

```rust
/// A second of the room, a quiet word and the room again, from `at`.
fn quiet_word(s: &mut Segmenter, at: Instant) -> usize {
    play(s, at, &[(0.0001, 1000), (0.0008, 400), (0.0001, 800)]).0.len()
}
#[test]
fn after_a_clear_voice_the_microphone_keeps_the_usual_rules_and_the_computer_sound_does_not() {
    for (source, quiet_phrases) in [(AudioSource::Microphone, 0), (AudioSource::System, 1)] {
        let (mut s, t) = (Segmenter::new(source), Instant::now());
        let (phrases, at) = play(&mut s, t, &[(0.0001, 1000), (0.05, 600), (0.0001, 1000)]);
        assert_eq!(phrases.len(), 1, "{source:?}");
        assert_eq!(quiet_word(&mut s, at), quiet_phrases, "{source:?}");
    }
}
#[test]
fn the_microphone_is_sensitive_again_two_minutes_after_the_last_clear_voice() {
    // (seconds between the end of the clear voice and the quiet word's room, phrases of the quiet word)
    for (later, quiet_phrases) in [(100, 0), (125, 1)] {
        let (mut s, t) = (Segmenter::new(AudioSource::Microphone), Instant::now());
        let (_, at) = play(&mut s, t, &[(0.0001, 1000), (0.05, 600), (0.0001, 1000)]);
        assert_eq!(quiet_word(&mut s, at + Duration::from_secs(later)), quiet_phrases, "{later} s later");
    }
    // A second loud phrase starts the two minutes anew.
    let (mut s, t) = (Segmenter::new(AudioSource::Microphone), Instant::now());
    let (_, at) = play(&mut s, t, &[(0.0001, 1000), (0.05, 600), (0.0001, 1000)]);
    let (_, at) = play(&mut s, at + Duration::from_secs(100), &[(0.0001, 1000), (0.05, 600), (0.0001, 1000)]);
    assert_eq!(quiet_word(&mut s, at + Duration::from_secs(60)), 0);
}
#[test]
fn a_loud_click_does_not_switch_the_microphone_to_the_usual_rules() {
    let (mut s, t) = (Segmenter::new(AudioSource::Microphone), Instant::now());
    let (phrases, at) = play(&mut s, t, &[(0.0001, 1000), (0.05, 100), (0.0001, 1000)]);
    assert!(phrases.is_empty());
    assert_eq!(quiet_word(&mut s, at), 1);
}
```

- [ ] **Шаг 2: Запустить.** Ожидание: не проходят строка `Microphone` первого теста, строка `100` и последняя проверка второго.
- [ ] **Шаг 3: Сделать правку.**
- [ ] **Шаг 4: Запустить `... test --lib audio:: --quiet`, затем все тесты Rust.** Ожидание: проходят.
- [ ] **Шаг 5: Дополнить пункт «Тихая речь» в `README.md`:** после громкого звука микрофон две минуты не ловит тихие звуки; тихо говорящему рядом с громкими колонками стоит надеть наушники.

### Task 3: Рабочий процесс — выдуманные фразы

**Файлы:**
- Изменить: `src-tauri/resources/whisper_worker.py`
- Изменить: `src-tauri/resources/test_whisper_worker.py`
- Изменить: `README.md` (пункт «Выдуманные фразы»)

**Связи:**
- Берёт: ничего.
- Даёт задаче 4: `WhisperInference.decode` возвращает тройку `(text, language, chances)`.

```python
# Whole texts Whisper writes over melodies, chimes and breath when nobody speaks: every one of them came out of
# a run on noise alone (22 December 2026). Matched against plain_words of the whole text.
STOCK = re.compile(
    r'thank you( very much| so much)?|thanks|you|bye( bye)?|goodbye'
    r'|((we|i) ?ll |(we|i) will )?(be right back|see you next time)'
    r'|all right|alright|amen|uh|oh|okay|ok|what ?s( up)?|hello everyone'
    r'|(\w+ )?музыка|м( м)+|[уао]х')
# Such a text stays when the sound is this likely to be in a language of the room. Invented ones scored up to
# 0.68 with Turbo, real ones said aloud from 0.80.
STOCK_LANGUAGE_CHANCE = 0.7

def is_stock(text): ...                 # bool: STOCK.fullmatch(plain_words(text))
def room_chance(chances, room): ...     # float: sum of chances[code] over room.split('+'); a missing code is 0.0
```

- `INVENTED`: к глаголам строки «субтитры …» добавить необязательное окончание `[аи]`.
- `clean_text`: текст без единой буквы и цифры (`re.search(r'[^\W_]', text)` ничего не нашёл) — пустой.
- `WhisperInference.decode` возвращает `(text, language, chances)`. `chances` — словарь из `info.all_language_probs` в комнате `ru+en`; `None`, если язык задан или вероятностей нет.
- `WhisperInference.language_chances(self, audio)` → `dict(self.model.detect_language(audio, vad_filter=True)[2])`.
- `transcribe`: после всех расшифровок фразы, если `text` — дежурная фраза (`is_stock`): `chances`, которых нет, берутся из `language_chances(audio)` (звук уже усилен); при `room_chance(chances, <язык из запроса>) < STOCK_LANGUAGE_CHANCE` текст пустой. Язык в ответе — как раньше.

- [ ] **Шаг 1: Написать тесты.** В `RecordingModel` добавить счётчик `self.checks = 0` и метод:

```python
def detect_language(self, audio=None, vad_filter=False, **options):
    self.checks += 1
    self.check_options = dict(options, vad_filter=vad_filter)
    return (self.probabilities[0][0] if self.probabilities else 'ru'), 0.0, self.probabilities
```

В `InventedTextTests`:

```python
def test_subtitle_credits_in_any_verb_form_are_dropped(self):
    for invented in ('Субтитры подогнали Симон.', 'Субтитры сделала DimaTorzok', 'Субтитры создавали DimaTorzok'):
        self.assertEqual(clean_text([invented]), '', invented)
    for spoken in ('Субтитры подогнали, осталось проверить.', 'Субтитры добавили вчера.'):
        self.assertEqual(clean_text([spoken]), spoken)

def test_a_text_without_a_letter_or_a_digit_is_empty(self):
    for nothing in ('.', '...', '— ?!', '♪'):
        self.assertEqual(clean_text([nothing]), '', nothing)
    self.assertEqual(clean_text(['— 100.']), '— 100.')
```

Новый класс `StockPhraseTests` (`worker(texts, probabilities)` как в `LanguageTests`, модель `small` на `cuda`):

| Тест | Что подаётся | Ожидание |
|---|---|---|
| `test_a_stock_phrase_over_sound_unlike_the_room_language_is_dropped` | комната `en`, текст каждой из: `Thank you.`, `Thanks.`, `you`, `Bye.`, `Bye-bye.`, `We'll be right back.`, `We'll see you next time.`, `See you next time.`, `All right.`, `Amen.`, `uh`, `Oh.`, `Okay.`, `What's up?`, `What's`, `Hello, everyone.`; вероятности `[('ru', 0.5), ('en', 0.33)]` | текст `''`, `model.checks == 1`, `check_options['vad_filter'] is True` |
| `test_a_stock_phrase_said_aloud_stays` | комната `en`, `Thank you.`, вероятности `[('en', 0.8), ('ru', 0.1)]`; затем `[('en', 0.7)]` и `[('en', 0.69)]` | `Thank you.`; при 0.7 остаётся, при 0.69 — `''` |
| `test_only_the_language_of_the_room_counts` | комната `en`, `you`, `[('ru', 0.9), ('en', 0.05)]`; комната `ru`, `ДИНАМИЧНАЯ МУЗЫКА`, `М-м-м`, `Ух!`, `[('en', 0.6), ('ru', 0.3)]`; комната `ru`, `Ух!`, `[('ru', 0.8)]` | `''`; `''` для трёх; `Ух!` |
| `test_a_mixed_room_adds_both_languages_and_checks_nothing_twice` | комната `ru+en`, `Thank you.`, `[('en', 0.4), ('ru', 0.2)]`; затем `[('en', 0.5), ('ru', 0.25)]` | `''` и `Thank you.`; в обоих случаях `model.checks == 0` |
| `test_a_mixed_room_without_language_chances_checks_the_language_itself` | комната `ru+en`, `Thank you.`; `model.transcribe` подменён и отдаёт `Info('en', None)`, `model.probabilities = [('en', 0.3)]` | `''`, `model.checks == 1` |
| `test_a_stock_phrase_inside_real_speech_is_never_touched` | комната `en`, `Thank you, see you tomorrow.` и `Классная музыка играет.`, вероятности `[('en', 0.1)]` | тексты целиком, `model.checks == 0` |
| `test_ordinary_text_costs_no_language_check` | комната `ru`, `Сделали SSR.` | `model.checks == 0` |

- [ ] **Шаг 2: Запустить тесты Python.** Ожидание: новые тесты не проходят по утверждениям: текст не пуст, проверок языка ноль.
- [ ] **Шаг 3: Сделать правку.**
- [ ] **Шаг 4: Запустить тесты Python.** Ожидание: `OK`, прежние тесты без правок, кроме мест, где разбирается пара от `decode`.
- [ ] **Шаг 5: Дополнить пункт «Выдуманные фразы» в `README.md`:** на мелодиях и звонках Whisper пишет «Thank you», «you», «Bye»; приложение убирает такую фразу, только когда она — весь текст и звук не похож на язык комнаты; сказанное вслух «Thank you» остаётся.

### Task 4: Рабочий процесс — повтор фразы, оборванной на запятой

**Файлы:**
- Изменить: `src-tauri/resources/whisper_worker.py`
- Изменить: `src-tauri/resources/test_whisper_worker.py`
- Изменить: `README.md` (пункт «Время фразы»)

**Связи:**
- Берёт у задачи 3: `decode` возвращает `(text, language, chances)`.
- Даёт: ничего.

```python
# Without timestamp tokens a model sometimes ends a long phrase at a comma inside a sentence: two of 560
# recordings with `small` on 22 December 2026. Such a text is short for its sound.
CUT_SHORT_WORDS_PER_SECOND = 1.4

def cut_short(text, samples): ...   # bool: text ends with ',' and len(text.split()) < 1.4 * samples / 16000
```

- `WhisperInference.decode(self, audio, hint, language, short_window, wide_search=False, timestamps=False)`: при `timestamps=True` проход идёт с отметками времени, какой бы ни была модель; предел текста (`token_limit`) считается для этого режима.
- `transcribe`: первый проход шёл без отметок времени и не попал под проверку повторов Turbo, а `cut_short(text, len(audio))` верно → ещё один проход `decode(audio, hint, language, False, timestamps=True)`. Берётся его результат (текст, язык, вероятности), если в его тексте больше слов (`len(text.split())`). Третьего прохода нет.

- [ ] **Шаг 1: Написать тесты.** В `DecodingTests` помощник, который подменяет `model.transcribe` и отдаёт тексты по очереди, запоминая настройки каждого вызова:

```python
def scripted(self, worker, texts):
    calls, queue = [], list(texts)
    def decode(audio, **options):
        calls.append(dict(options, short_window=worker.model.short_window))
        return iter([Segment(queue.pop(0))]), Info('ru', [])
    worker.model.transcribe = decode
    return calls
```

| Тест | Что подаётся | Ожидание |
|---|---|---|
| `test_a_text_cut_at_a_comma_is_decoded_again_with_timestamps` | `small` на `cuda`, 10 с звука, тексты по очереди `'Он сказал,'`, `'Он сказал, что придёт завтра.'` | итог — второй текст; два вызова; `without_timestamps` в них `True`, затем `False`; `max_new_tokens` второго вызова равен `worker.token_limit(160000, '', False)` |
| `test_the_longer_of_the_two_texts_is_kept` | то же, второй текст `'Он,'` | итог `'Он сказал,'`, два вызова |
| `test_fast_speech_ending_with_a_comma_is_not_decoded_again` | 2 с звука, `'раз, два, три, четыре, пять,'` | один вызов |
| `test_a_text_that_ends_a_sentence_is_not_decoded_again` | 10 с, `'Он сказал.'` | один вызов |
| `test_a_pass_with_timestamps_is_final` | `small` на `cpu` и модель `custom` на `cuda`, 10 с, `'Он сказал,'` | один вызов |
| `test_fast_turbo_decodes_a_cut_text_again_with_the_full_window` | `large-v3-turbo-fast`, 10 с, `'Он сказал,'`, `'Он сказал, что придёт завтра.'` | два вызова; `short_window` `True`, затем `False`; `without_timestamps` `True`, затем `False`; итог — второй текст |
| `test_a_second_cut_text_is_not_decoded_a_third_time` | `small` на `cuda`, 10 с, `'Он сказал,'`, `'Он сказал, что придёт,'` | два вызова, итог — второй текст |

- [ ] **Шаг 2: Запустить тесты Python.** Ожидание: новые не проходят (один вызов вместо двух).
- [ ] **Шаг 3: Сделать правку.**
- [ ] **Шаг 4: Запустить тесты Python.** Ожидание: `OK`.
- [ ] **Шаг 5: Дополнить пункт «Время фразы» в `README.md`:** если текст без отметок времени оборвался на запятой и слов в нём мало для такой длины звука, фраза расшифровывается ещё раз с отметками; такая реплика появляется позже.

### Task 5: Словарь комнаты в ядре

**Файлы:**
- Изменить: `src-tauri/src/core.rs` (`RoomPrep`, `recognition_hint`, тесты)
- Изменить: `src-tauri/src/session.rs` (`RoomSession::recognition`, тесты)
- Изменить: `src-tauri/src/lib.rs` (`spawn_decoder`)
- Изменить: `src-tauri/src/transcription.rs` (тест предела заголовка)
- Изменить литералы `RoomPrep { … }` в тестах: `context.rs`, `rooms.rs`, `session.rs`, `core.rs` — добавить `..Default::default()` или `terms`

**Связи:**
- Берёт: ничего.
- Даёт задаче 6: в JSON подготовки поле `terms` (строка), предел 400 знаков, текст ошибки «Имена и термины должны быть не длиннее 400 знаков».

```rust
pub struct RoomPrep { pub goal: String, pub context: String, pub answer_style: String, pub terms: String }
pub const MAX_PREP_TERMS_CHARS: usize = 400;

/// What the recogniser is told to expect in a phrase: the terms of the room, then the terms from the settings.
/// Items are split at commas and line breaks, trimmed, stripped of control characters and joined with ", ".
/// An item that differs from an earlier one only in the case of its letters is left out.
pub fn recognition_hint(room: &str, global: &str) -> String;
```

- `RoomPrep::validate`: `terms` длиннее `MAX_PREP_TERMS_CHARS` → «Имена и термины должны быть не длиннее 400 знаков»; управляющие знаки запрещены во всех четырёх полях, перевод строки и табуляция разрешены.
- `RoomPrep::is_empty` по-прежнему смотрит на три поля, которые читает модель; пояснение к нему говорит, что словарь идёт в распознавание и в счёт не входит. Запросы к модели (`context.rs`) словарь не получают.
- `RoomSession`: `pub fn recognition(&self, global_hint: &str) -> (String, SpeechLanguage)` — подсказка (`recognition_hint` из словаря открытой комнаты и `global_hint`) и язык комнаты; без комнаты — `recognition_hint("", global_hint)` и язык по умолчанию.
- `spawn_decoder`: общий список читается из настроек, как сейчас, затем одним обращением к сессии берутся подсказка и язык. Замки `view` и `session` не держатся одновременно.

- [ ] **Шаг 1: Написать тесты.**

`core.rs`:

```rust
#[test]
fn the_terms_of_a_room_are_limited_and_checked_like_the_rest_of_its_preparation() {
    let terms = |text: &str| RoomPrep { terms: text.into(), ..Default::default() };
    assert!(terms(&"🙂".repeat(400)).validate().is_ok());
    assert!(terms("Kafka, Redis\nИванов\tПетров").validate().is_ok());
    assert_eq!(terms(&"я".repeat(401)).validate().unwrap_err(), "Имена и термины должны быть не длиннее 400 знаков");
    assert_eq!(terms("a\u{7}b").validate().unwrap_err(), "Подготовка не должна содержать управляющие символы");
}
#[test]
fn a_room_saved_before_the_terms_existed_opens_with_none() {
    let prep: RoomPrep = serde_json::from_str(r#"{"goal":"Цель","context":"","answerStyle":""}"#).unwrap();
    assert_eq!(prep.terms, "");
    assert_eq!(serde_json::to_value(RoomPrep { terms: "Kafka".into(), ..Default::default() }).unwrap()["terms"], "Kafka");
}
#[test]
fn the_terms_are_for_the_recogniser_and_leave_the_preparation_empty_for_the_model() {
    assert!(RoomPrep { terms: "Kafka".into(), ..Default::default() }.is_empty());
}
#[test]
fn the_recogniser_hears_the_terms_of_the_room_first_and_each_term_once() {
    assert_eq!(recognition_hint("Kafka, Redis\nИванов", "SSR, redis, спринт"), "Kafka, Redis, Иванов, SSR, спринт");
    assert_eq!(recognition_hint("", " SSR, метатеги "), "SSR, метатеги");
    assert_eq!(recognition_hint("Kafka", ""), "Kafka");
    assert_eq!(recognition_hint(" ,\n, \r\n", " , "), "");
    assert_eq!(recognition_hint("Entity\u{7}Framework,\tgRPC", ""), "Entity Framework, gRPC");
    assert_eq!(recognition_hint("Разговор про SSR и метатеги", ""), "Разговор про SSR и метатеги");
}
```

Прежние тесты `core.rs`: в `the_window_state_starts_with_an_empty_preparation` и `the_preparation_reads_and_writes_the_window_names` ожидаемый JSON получает `"terms":""`.

`session.rs`: в `preparation_belongs_to_the_open_room_and_survives_a_restart` и `a_room_like_the_open_one_takes_its_preparation_and_language_only` подготовка получает `terms: "Kafka, Иванов".into()` (сравнения целиком уже есть). Новый тест:

```rust
#[test]
fn every_phrase_is_decoded_with_the_terms_and_the_language_of_the_open_room() {
    let path = std::env::temp_dir().join(format!("sobesednik-session-{:032x}", rand::random::<u128>()));
    let mut session = RoomSession::new(RoomStore::open(path.clone()).unwrap());
    assert_eq!(session.recognition("SSR"), ("SSR".to_string(), SpeechLanguage::default()));
    session.create().unwrap();
    let id = session.room.as_ref().unwrap().id.clone();
    session.set_prep(&id, RoomPrep { terms: "Kafka\nRedis".into(), ..Default::default() }).unwrap();
    session.set_language(&id, SpeechLanguage::En).unwrap();
    assert_eq!(session.recognition("SSR, kafka"), ("Kafka, Redis, SSR".to_string(), SpeechLanguage::En));
    drop(session); cleanup(path);
}
```

`transcription.rs`:

```rust
#[test]
fn the_terms_of_a_room_and_of_the_settings_together_fit_the_worker_header_limit() {
    let hint = crate::core::recognition_hint(&"🙂".repeat(400), &"😀".repeat(400));
    assert_eq!(hint.chars().count(), 802);
    let header = transcribe_header(320000, &hint, SpeechLanguage::RuEn).to_string();
    assert!(header.len() < 4096 - 64, "{} bytes", header.len());   // 64 bytes are left for the lane and the playback length
}
```

- [ ] **Шаг 2: Запустить тесты Rust.** Ожидание: не собирается (нет поля `terms`, нет `recognition_hint` и `recognition`).
- [ ] **Шаг 3: Сделать правку.**
- [ ] **Шаг 4: Запустить тесты Rust.** Ожидание: `test result: ok`.

### Task 6: Словарь комнаты в окне

**Файлы:**
- Изменить: `src/types.ts`, `src/room-prep.ts`, `src/room-prep-panel.tsx`, `src/settings-dialog.tsx`
- Изменить тесты: `src/room-prep.test.mjs`, `tools/browser-check/prep.spec.mjs`
- Изменить: `README.md` (раздел «Подготовка комнаты», пункт «Имена и термины»)

**Связи:**
- Берёт у задачи 5: поле `terms` в подготовке, предел 400.
- Даёт: ничего.

- `types.ts`: `RoomPrep` получает `terms: string`; `emptyState.roomPrep` — `terms: ''`.
- `room-prep.ts`: `prepLimits.terms = 400`; `emptyPrep`, список полей, `prepIsEmpty`, `samePrep`, `fieldsOverLimit`, `cleanPrep`, `encodePrepDraft` работают с четырьмя полями. `decodePrepDraft`: черновик без `terms` читается со словарём `''`; `terms` не строкой — не черновик.
- `room-prep-panel.tsx`: четвёртое поле, последним:
  - подпись «Имена и термины», `id` `prep-terms`, 3 строки;
  - подсказка в поле: «Например: Kubernetes, Kafka, Иванов»;
  - пояснение под полем: «Слова для распознавания речи, через запятую или с новой строки. Чем короче список, тем лучше.»
  - вводная строка панели: «Модель читает цель, контекст и «Как отвечать» перед каждым ответом в этой комнате. Итог учитывает цель и контекст. Имена и термины нужны распознаванию речи.»
- `settings-dialog.tsx`: пояснение под общим списком: «Слова, которые модель путает: имена, названия, термины. Например: SSR, метатеги, спринт. Список действует во всех комнатах; слова одного разговора удобнее записать в подготовке комнаты.»

- [ ] **Шаг 1: Написать тесты.** `src/room-prep.test.mjs`: во все литералы подготовки добавить `terms`; новые проверки:

```js
test('the terms of a room are a field of its preparation', () => {
  assert.deepEqual(fieldsOverLimit({ ...emptyPrep, terms: '🙂'.repeat(400) }), []);
  assert.deepEqual(fieldsOverLimit({ ...emptyPrep, terms: 'я'.repeat(401) }), ['terms']);
  assert.equal(prepIsEmpty({ ...emptyPrep, terms: 'Kafka' }), false);
  assert.equal(samePrep({ ...emptyPrep, terms: 'Kafka' }, { ...emptyPrep, terms: 'Redis' }), false);
  assert.deepEqual(cleanPrep({ ...emptyPrep, terms: 'Kafka\r\nRedis\u0007' }), { ...emptyPrep, terms: 'Kafka\nRedis ' });
});
test('a draft written before the terms existed is read with none', () => {
  assert.deepEqual(decodePrepDraft('{"goal":"Цель","context":"Резюме","answerStyle":"Коротко"}'), { goal: 'Цель', context: 'Резюме', answerStyle: 'Коротко', terms: '' });
  assert.equal(decodePrepDraft('{"goal":"","context":"","answerStyle":"","terms":1}'), null);
});
```

`tools/browser-check/prep.spec.mjs`: `prep` получает `terms: 'Kubernetes, Иванов'`, `fillPrep` заполняет поле «Имена и термины», тест копии комнаты проверяет его значение в новой комнате. Новые тесты:

```js
test('a room with nothing but terms can be saved and copied', async ({ page }) => {
  await openPrep(page);
  await field(page, 'Имена и термины').fill('Kafka\nRedis');
  await button(page, 'Сохранить').click();
  await expect.poll(async () => (await calls(page, 'set_room_prep')).map(call => call.prep.terms)).toEqual(['Kafka\nRedis']);
  await expect(button(page, 'Новая комната с такой же подготовкой')).toBeEnabled();
});
test('too long a list of terms cannot be saved', async ({ page }) => {
  await openPrep(page);
  await field(page, 'Имена и термины').fill('я'.repeat(401));
  await expect(button(page, 'Сохранить')).toBeDisabled();
  await expect(panel(page).getByText('401 из 400', { exact: true })).toHaveClass(/error-text/);
});
```

- [ ] **Шаг 2: Запустить тесты Node и браузера.** Ожидание: новые не проходят.
- [ ] **Шаг 3: Сделать правку.**
- [ ] **Шаг 4: Запустить тесты Node, проверку типов и тесты браузера.** Ожидание: `fail 0`, пустой вывод, все `passed`.
- [ ] **Шаг 5: Обновить `README.md`.** Раздел «Подготовка комнаты»: четвёртое поле (для распознавания, а не для модели; до 400 знаков; работает вместе с общим списком; копируется в новую комнату; короткий список лучше длинного: длинный список латинских слов сдвигает написание других слов на латиницу). Пункт «Имена и термины» раздела «Качество расшифровки»: общий список действует во всех комнатах, слова одного разговора — в подготовке комнаты.

### Task 7: Сверка с опытом и замеры

**Файлы:**
- Вне git, в `artifacts/recognition-quality/hold-trial/`: сценарий сборки нарезки из нового `audio.rs` с двумя входами (звук компьютера и микрофон), сценарии сверки, файлы результатов, дополнение `README.md` этой папки.
- Изменить: `docs/superpowers/specs/2026-12-22-recognition-accuracy-design.md` — числа замеров на настоящем коде, если они отличаются от пробных.

**Связи:**
- Берёт у задач 1–6: готовый код.
- Даёт: числа для отчёта пользователю.

Сценарии и числа «до» описаны в `artifacts/recognition-quality/hold-trial/README.md`. Время в прогонах не используется для выводов, если видеокарту делит другая программа.

- [ ] **Шаг 1: Нарезка против пробной.** Собрать библиотеку из нового `audio.rs`. На 1020 записях нарезка звука компьютера совпадает с `proto7.dll` с выбранными параметрами. На составных потоках (`streams.py`) нарезка микрофона совпадает с `proto7.dll` с `confident 120`: шумовых фраз после громкого голоса 45, тихий голос один — потеря звука не больше 0,04 %. Каждое расхождение разобрать: допустимы только счёт после принудительного деления, время без пакетов и момент включения памяти микрофона.
- [ ] **Шаг 2: Текст на Turbo.** 560 записей и 460 отложенных, новый `whisper_worker.py`, счёт сценарием `artifacts/recognition-quality/meaning/meaning.py`. Ожидание: ошибок не больше 580 и 500 (допуск на разброс прогонов — 5), записей без текста 0, слов, потерянных в конце, не больше 3 и 0.
- [ ] **Шаг 3: Текст на `small`.** 560 записей. Ожидание: ошибок не больше 983 (допуск 8), слов, потерянных в конце, не больше 24.
- [ ] **Шаг 4: Шум.** 308 случаев в комнатах «русский», «английский», «русский + английский», на Turbo и на `small`. Ожидание: выдуманных текстов не больше, чем в 0.9.0 (Turbo: 0, 39, 36; `small`: 0, 37, 37).
- [ ] **Шаг 5: Настоящие дежурные фразы** голосом Windows (чисто, тихо, совсем тихо, с шумом) в комнатах «английский» и «русский + английский». Ожидание: на Turbo остаются все 63, на `small` — не меньше 62. Если проверка языка с проверкой голоса даёт другие вероятности, чем в опыте, и ожидание не выполняется — определять язык так, как в опыте (по всей усиленной фразе, без проверки голоса), и повторить шаги 4 и 5.
- [ ] **Шаг 6: Девять сцен с двумя источниками и эхом.** Ожидание: слова всех 18 дорожек те же, что в 0.9.0.
- [ ] **Шаг 7: Все тесты.** Rust, Python, Node, типы, браузер, Linux (WSL). Ожидание: всё проходит.
- [ ] **Шаг 8: Вкладка «Подготовка» в собранном приложении.** Собрать приложение, открыть комнату, записать словарь, сохранить, закрыть и открыть приложение: словарь на месте; комната, сохранённая версией 0.9.0, открывается с пустым словарём.
- [ ] **Шаг 9: Записать числа** в замысел (раздел «Что показали замеры») и в `README.md` папки опыта.

---

## Что изменилось при выполнении

План выполнен 22 декабря 2026. Ниже — места, где код разошёлся с текстом задач, и почему. Замеры на коде приложения записаны в замысле, раздел «На коде приложения, после правок».

- **Заголовки задач** написаны как `### Task N:`: этого требуют служебные сценарии, которые режут план на задачи.
- **Задача 1.** Поля `clear_frames` и `confident_until` появились в задаче 2: в задаче 1 их никто не читал, и сборка предупреждала бы о лишних полях.
- **Задача 2.** Третий тест проверяет два случая: один щелчок и два щелчка в двух фразах. Второй случай держит правило «0,2 с уверенного голоса в одной фразе».
- **Задача 3.** Вместо `room_chance(chances, room)` в коде `speech_chance(chances)`: вероятности русского и английского складываются в любой комнате. Причина — замечание независимой проверки: по первому варианту настоящее «Thank you» с русским акцентом могло пропадать в комнате «английский», а английская фраза — в комнате «русский».
- **Задача 4.** Тест границы «1,4 слова в секунду» проверяет обе стороны границы. Ожидаемые пределы длины текста записаны числами (360 и 361).
- **Задача 5.** `recognition_hint` читает каждый список не дальше его 400 знаков: файл комнаты при чтении не проверяется, а слишком длинный запрос рабочий процесс Whisper отвергает. В `context.rs` добавлены две проверки того, что словарь не попадает в запросы к модели.
- **После независимой проверки** в нарезку добавлены два правила, которых в задачах не было:
  - пауза в потоке сразу после закрытой фразы — тоже разрыв: `flush` запоминает конец фразы в `pre_end`, и звук после паузы оценивается заново;
  - фраза, которую удерживал так и не стихший звук, оценивается по самой длинной цепочке голосовых блоков (`extend_run`, `best_run`), как это сделала бы версия 0.9.0. Без этого шум с перепадами громкости давал лишнюю фразу в 4–9 раз чаще.
- **Тесты после проверки.** Добавлены тесты на правила, которые раньше ничем не были закреплены: пробная копия по общему счёту, обычные пороги микрофона после уверенного голоса, пересчёт после принудительного деления, фон после разрыва и после потерянных пакетов, окно фона в три секунды, верхняя сторона границы «три уровня фона». Каждый тест проверен намеренной поломкой кода.
- **Не сделано в этой работе:** два теста браузера `hotkeys.spec.mjs` (строки 24 и 123) падают и на коде 0.9.0: тест не обновили, когда в 0.8.0 изменилось окно настроек.
