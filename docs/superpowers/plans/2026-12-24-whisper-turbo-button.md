# Turbo по кнопке для видеокарт NVIDIA - план работ

> **Для исполнителя:** обязательный навык - superpowers:subagent-driven-development или superpowers:executing-plans. Шаги отмечаются флажками (`- [ ]`).

**Цель:** человек с подходящей видеокартой NVIDIA нажимает одну кнопку, приложение скачивает 2,2 ГБ, и расшифровка идёт на видеокарте моделью Turbo. Если видеокарта подвела, расшифровка сама продолжается на процессоре.

**Устройство:** Новый модуль Rust `turbo.rs` хранит всё о Turbo: что лежит на диске, что выбрал человек, что сейчас происходит и что об этом сказать. Он же решает, запускать ли распознавание на видеокарте, и переходит на процессор после сбоя. `whisper_worker.py` получает ключ `--ways`: библиотеки скачало приложение, поэтому первый проход идёт по проверочной записи, а причина сбоя называется одним словом. Узнать видеокарту и распаковать библиотеки помогает отдельный маленький файл `graphics_card.py`. Качает прежний код из `model_download.rs`.

**Технологии:** Rust (Tauri 2, reqwest 0.12, tokio, serde), Python 3.14 (faster-whisper 1.2.1, CTranslate2 4.7.2, ctypes, zipfile, unittest), TypeScript и React, Playwright.

**Замысел:** `docs/superpowers/specs/2026-12-24-whisper-turbo-button-design.md`, одобрен 24 декабря 2026. Исполнитель читает его вместе с планом. Раздел "Чего нельзя допустить" - часть требований к каждой задаче. Тексты для человека берутся из таблиц замысла дословно.

**Когда начинать:** после задач 10 и 11 плана `2026-12-24-whisper-windows-setup.md` и исправлений независимой проверки. Перед первой правкой все изменённые и новые файлы копируются в папку журнала (`.superpowers/sdd/…/main-work/`): основную работу можно выпустить и закоммитить без Turbo.

## Общие требования

- В плане нет шагов коммита. Исполнитель не запускает `git commit` и `git push`, ничего не выпускает и не отвечает в issue.
- Работа идёт в своей рабочей копии. Файлы основной папки проекта можно только читать.
- Файлы подключения моделей не меняются: `src/connections-dialog.tsx`, `src/connection-card.tsx`, `src/provider-panel.tsx`, `src-tauri/src/providers.rs` и папка `src-tauri/src/providers/`.
- Номер версии остаётся 0.10.0. В `settings.json` новых полей нет.
- Репозиторий открыт всем. В код, тесты и документы не попадают имена людей и пути с этого компьютера.
- Собранный установщик не запускается под учётной записью пользователя.
- Скачивать можно только пакет cuBLAS (553 МБ, pypi.org) и до 50 МБ начала Turbo (huggingface.co). После проверки оба удаляются. Новых библиотек Rust и пакетов npm нет.
- Прежние тесты проходят. Меняются только те ожидания, что названы в задачах.
- У тех, кто указал свою папку NVIDIA или свой Python, ничего не меняется. В Linux Turbo не предлагается.
- Комментарии в коде - по-английски, тексты для человека - по-русски. В новых строках только дефис `-` и прямые кавычки.
- Числа из замысла: Compute Capability от 7.5; память от 4 ГБ (видеокарты называют чуть меньше, поэтому порог 3 700 000 000 байт); драйвер от 528.33, то есть `cuDriverGetVersion()` от 12000; скачать 2 174 828 879 байт; на диске 2 392 857 791 байт и текст лицензии; запас 200 МБ; верна хотя бы половина слов; включение ждём до 90 с, как и прежде.
- 1 ГБ на карточке - 1 000 000 000 байт, с одним знаком после запятой: "0,9 из 2,2 ГБ". Скачанное округляется вниз, остаток - это целое минус скачанное.
- Команды проверки те же, что в плане основной работы. Python: `C:\Python314\python.exe -X utf8 -m unittest test_whisper_worker test_graphics_card` в `src-tauri/resources`.

## На что смотреть при проверке

Случаи, которые замысел подразумевает, но в его списке проверок их нет. Тест на каждый стоит в задаче, которой принадлежит код.

1. **Процесс на видеокарте замолчал, а не ответил ошибкой:** ноутбук уснул, драйвер обновился. Фраза не теряется, распознавание поднимается на процессоре, причина - "Видеокарта не ответила" (задачи 4 и 6).
2. **Посреди слушания открыли игру, и память видеокарты кончилась.** Карточка потом говорит про память, а не общими словами (задачи 1, 4 и 6).
3. **Человек начал слушание в ту секунду, когда Turbo докачалась.** Слушание не прерывается, Turbo включается после него (задача 6).
4. **Приложение закрыли посреди распаковки или проверки видеокарты.** В следующий раз 553 МБ не качаются заново (задача 5).
5. **Сбой не по вине видеокарты:** нет пакета, пропал Python. Turbo не объявляется неисправной, карточка установки говорит о настоящей причине (задача 3).

## Новые файлы

| Файл | За что отвечает |
| --- | --- |
| `src-tauri/resources/probe_phrase.wav`, `probe_phrase.txt` | запись для проверки видеокарты; её слова, автор и лицензия |
| `src-tauri/resources/graphics_card.py`, `test_graphics_card.py` | какая видеокарта стоит; распаковка библиотек NVIDIA |
| `src-tauri/tauri.windows.conf.json` | эти файлы едут только в сборки для Windows |
| `src-tauri/src/turbo.rs` | что скачано, что выбрано, что показать; видеокарта или процессор |
| `src-tauri/src/graphics_card.rs` | запуск `graphics_card.py` и чтение ответа |
| `src-tauri/src/turbo_install.rs` | порядок: библиотеки, проверка видеокарты, модель |
| `src/turbo.ts`, `src/turbo-panel.tsx`, `src/turbo.test.mjs` | тексты карточки и блока; блок в настройках |
| `tools/browser-check/turbo.spec.mjs` | проверки в браузере |

---

### Task 1: Процесс распознавания - проверочная запись, два способа, причины

**Files:**
- Modify: `src-tauri/resources/whisper_worker.py`, `src-tauri/resources/test_whisper_worker.py`, `Build.ps1`
- Create: `src-tauri/resources/probe_phrase.wav`, `src-tauri/resources/probe_phrase.txt`, `src-tauri/tauri.windows.conf.json`

**Interfaces:**
- Produces: ключ `--ways int8_float16,int8_float32`. Он значит: папку `--cuda-lib-dir` скачало приложение, вот способы вычислений по порядку. Без него всё как раньше.
- Produces: `WhisperInference(cuda_lib_dir, choice='auto', models_dir=None, ways=())`; `candidate_models(choice, device, downloaded=False)`; `card_failure(error, own) -> str`; `probe_phrase() -> (audio, words)`; `reads_right(text) -> bool`; `open_nvidia_library(downloaded)`.
- Produces: в ответе `warmup` с `--ways` есть `"way"` - сработавший способ. Новые слова причин, только с `--ways`: `no_card`, `card_memory`, `wrong_text`, `library_broken`. Ошибка фразы с `--ways` тоже несёт `code`.

- [ ] **Step 1: Запись.** `probe_phrase.wav`: 16 кГц, один канал, 16 бит, из записи `ru_ru_241` набора `google/fleurs` (раздел `test`, версия `70bb2e84b976b7e960aa89f1c648e09c59f894dd`). `probe_phrase.txt`: первая строка - слова "Сцены показывают на пирамидах, и разные пирамиды освещаются.", ниже - "FLEURS, Google, CC BY 4.0" и адрес набора. Проверка: 84 960 отсчётов, файл не больше 175 КБ, полный путь распознавания на процессоре даёт 8 слов из 8.
- [ ] **Step 2: Тесты порядка моделей**

```python
self.assertEqual(candidate_models('auto', 'cuda', downloaded=True), ['large-v3-turbo-fast'])
self.assertEqual(candidate_models('small', 'cuda', downloaded=True), ['small'])
# Turbo of the button changes nothing for one's own folder and for the processor.
self.assertEqual(candidate_models('auto', 'cuda')[0], 'large-v3-turbo')
self.assertEqual(candidate_models('auto', 'cpu')[0], 'small')
# Both names of Turbo lie in one folder.
self.assertEqual(model_location('large-v3-turbo-fast', models), str(Path(models) / 'large-v3-turbo'))
```

- [ ] **Step 3: Тесты проверочного прохода.** Поддельная модель возвращает текст по способу вычислений.
  - `test_the_first_way_that_reads_the_phrase_is_taken`: верный текст → `way == 'int8_float16'`, модель создана один раз.
  - `test_a_wrong_text_leads_to_the_second_way`: первый способ даёт `'!!!!!!!!'` → `way == 'int8_float32'`; когда создаётся вторая модель, первой в памяти уже нет (`weakref`).
  - `test_a_way_the_card_does_not_know_leads_to_the_second`: `ValueError('Requested int8_float16 compute type, but the target device or backend do not support efficient int8_float16 computation.')` → `int8_float32`.
  - `test_a_text_wrong_both_ways_is_named`: `code == 'wrong_text'`; одного рабочего после неверного текста не пробуют.
  - `test_half_of_the_words_is_enough`: четыре слова из восьми → годится, три → нет; порядок и пропавшее первое слово не мешают.
  - `test_ones_own_folder_still_warms_up_on_silence`: без `ways` проход идёт по `np.zeros(16000)`, тип вычислений прежний.
- [ ] **Step 4: Тесты причин.** `card_failure`: `'CUDA failed with error no CUDA-capable device is detected'` → `no_card`; `'CUDA failed with error out of memory'` → `card_memory`; `MemoryError()` → `no_memory`; сломанная своя модель → `model_broken`; остальное → `other`. Без `ways` те же ошибки дают прежние слова (`other`, `no_memory`). Ошибка фразы: с `ways` в ответе есть `"code": "card_memory"`, без `ways` поля `code` нет.
- [ ] **Step 5: Тесты библиотеки.** `test_a_broken_library_is_named_at_once` (только Windows): файл `cublas64_12.dll` из 100 нулей → `StartError`, `code == 'library_broken'` с `ways` и `'other'` со своей папкой, меньше чем за секунду; модель не создаётся. Папка с русскими буквами и пробелом.
- [ ] **Step 6: Запустить тесты.** Expected: новые падают, потому что функций и ключа ещё нет.
- [ ] **Step 7: Код.** Библиотека открывается по имени так же, как её ищет CTranslate2: `ctypes.WinDLL('cublas64_12.dll', winmode=0)`, перед этим `SetErrorMode(0x8001)`, чтобы Windows не показала своё окно. Второй способ пробуется только после неверного текста или отказа от способа. От первой модели хранится текст ошибки, а не сама ошибка: иначе видеокарта держала бы две модели. Проверочный проход - тот же вызов, что был по тишине.
- [ ] **Step 8: Сборка.** `tauri.windows.conf.json` добавляет в `bundle.resources` файлы `probe_phrase.wav`, `probe_phrase.txt`, `graphics_card.py`; `Build.ps1` копирует их в папку без установщика.
- [ ] **Step 9: Запустить тесты Python.** Expected: `OK`, в Windows и в Linux.

---

### Task 2: Какая видеокарта стоит и распаковка библиотек

**Files:**
- Create: `src-tauri/resources/graphics_card.py`, `src-tauri/resources/test_graphics_card.py`

**Interfaces:**
- Produces: `graphics_card.py card` печатает одну строку JSON: `{"type":"card","name":str,"memory":int,"capability":int,"cuda":int}` или `{"type":"no_card","message":str}`. `capability` - старший номер на 10 плюс младший: 7.5 → 75, 12.0 → 120.
- Produces: `graphics_card.py unpack ARCHIVE FOLDER` печатает `{"type":"unpacked"}` или `{"type":"error","code":"wrong_sum"|"no_space"|"other","message":str}`. В `FOLDER` появляются `nvidia/cublas/bin/cublas64_12.dll`, `nvidia/cublas/bin/cublasLt64_12.dll` и `License.txt`.

- [ ] **Step 1: Тесты.** Вместо драйвера - поддельный объект с теми же функциями.
  - `test_the_first_card_is_described`: `{'type':'card','name':'NVIDIA GeForce GTX 1650','memory':4294770688,'capability':75,'cuda':12020}`.
  - `test_without_a_driver_or_a_card_there_is_none`: нет `nvcuda.dll`; `cuInit` вернул 100; видеокарт ноль. Каждый раз `no_card`, код выхода 0.
  - `test_the_two_libraries_and_the_licence_come_out`: маленький архив с `RECORD`; лишних файлов в папке нет, третья библиотека `nvblas64_12.dll` не распакована.
  - `test_a_file_unlike_its_sum_is_refused`: `code == 'wrong_sum'`, файла с чужим содержимым в папке нет.
  - `test_unpacking_starts_over_what_was_cut_short`: в папке уже лежит половина файла → после распаковки он целый.
- [ ] **Step 2: Запустить.** Expected: `ModuleNotFoundError: graphics_card`.
- [ ] **Step 3: Код.** Суммы - из `RECORD` архива (SHA-256 в base64url без `=`), считаются по мере распаковки, кусками по 1 МБ. Текст лицензии - `nvidia_cublas_cu12-12.9.2.10.dist-info/licenses/License.txt`. `ENOSPC` → `no_space`.
- [ ] **Step 4: Запустить.** Expected: `OK`. Настоящая видеокарта этого ноутбука: `capability` 120, ответ быстрее секунды.

---

### Task 3: Что известно о Turbo и что показать

**Files:**
- Create: `src-tauri/src/turbo.rs`
- Modify: `src-tauri/src/recognition.rs` (причины), `src-tauri/src/core.rs` (`AppState.turbo`), `src-tauri/src/lib.rs` (`mod turbo;`)

**Interfaces:**
- Consumes: `recognition::{Cause, StartFailure, is_auto}`, `model_download::{Model, ModelFile}`, `transcription::WarmupResult`.
- Produces, `recognition.rs`: `Cause::{NoCard, CardMemory, WrongText, LibraryBroken}` со словами из задачи 1; `cause_of` их узнаёт. До карточки установки они не доходят, её слова для них - как для `Other`.
- Produces, `turbo.rs`:

```rust
pub const MODEL: &str = "large-v3-turbo";
pub const FAST: &str = "large-v3-turbo-fast";
pub const WAYS: [&str; 2] = ["int8_float16", "int8_float32"];
pub fn model() -> Model;      // пять файлов из таблицы замысла
pub fn archive() -> Model;    // "nvidia-12.9.2.10.wheel", один файл пакета

pub struct GraphicsCard { pub name: String, pub memory: u64, pub capability: u32, pub cuda: u32 }
/// Why the card let Turbo down.
pub enum Reason { NoCard, CardMemory, WrongText, LibrariesBroken, ModelBroken, Memory, NoAnswer }
impl Reason { pub fn of(cause: &Cause) -> Option<Self>; pub fn text(self) -> &'static str; pub fn code(self) -> &'static str }

/// What recognition starts with on the card.
pub struct Graphics { pub folder: PathBuf, pub ways: String }

#[serde(tag = "stage", rename_all = "camelCase")]
pub enum Stage {
    Offer { saved: u64, total: u64 }, Downloading { saved: u64, total: u64, retrying: bool }, Checking, CheckingCard,
    DownloadFailed { reason: String, saved: u64, total: u64 }, Refused { reason: String },
    Waiting, Starting, Working { card: Option<String> }, Off, Failed { reason: String, again: bool },
    OtherSettings { fields: Vec<&'static str> }, OldDriver, OldCard,
}
/// `card`: the main window shows it too. `locked`: only "Отменить" may be pressed now.
pub struct View { #[serde(flatten)] pub stage: Stage, pub card: bool, pub locked: bool }

#[serde(rename_all = "camelCase")]
pub enum Action { Install, DownloadAgain, Cancel, Dismiss, Retry, SwitchOn, SwitchOff, Remove }
impl View { pub fn allows(&self, action: Action) -> bool }

pub struct Turbo { /* Mutex inside */ }
impl Turbo {
    /// `whisper`: the app's folder `whisper`, None outside Windows. `beside_worker`: Turbo lies beside whisper_worker.py.
    pub fn open(whisper: Option<PathBuf>, beside_worker: bool) -> Self;
    pub fn view(&self, state: &AppState) -> Option<View>;
    /// Starts on the card when Turbo is to be used, else or after its failure on the processor.
    pub fn start<T>(&self, settings: &Settings, launch: impl FnMut(Option<&Graphics>, &str) -> Result<(T, WarmupResult), StartFailure>) -> Result<(T, WarmupResult), StartFailure>;
    /// The worker on the card is gone in the middle of listening. Nothing when it was not Turbo.
    pub fn let_down(&self, why: Option<&StartFailure>);
    /// Turbo is ready and chosen but does not run yet.
    pub fn wants_a_start(&self, settings: &Settings) -> bool;
    pub fn card_asked(&self) -> bool;
    pub fn card_is(&self, card: Option<GraphicsCard>);
    pub fn dismiss(&self); pub fn switch(&self, on: bool); pub fn retry(&self);
    /// "Удалить": first off, then, when no worker holds them, the files.
    pub fn ask_removal(&self); pub fn remove_if_asked(&self);
}
```

  Файл `whisper\turbo.json`: `{dismissed, off, installed, way, refused}`, все поля необязательны. Нечитаемый файл - как пустой. Не записался - выбор действует до закрытия, причина в журнале.

- [ ] **Step 1: Тесты условий** (`GraphicsCard` и `view`). Каждая строка - свой случай, начальное состояние: распознавание работает, три поля `auto`, видеокарта подходит, на диске пусто.
  - Подходит: `capability` 75, память 4 294 770 688, `cuda` 12000 → `Offer { saved: 0, total: 2_174_828_879 }`, `card: true`.
  - `capability` 61 или память 3 221 225 472 → `OldCard`; `cuda` 11080 → `OldDriver`; у обоих `card: false`. Старая видеокарта важнее старого драйвера.
  - Видеокарты нет или о ней ещё не спросили, Turbo не скачана → `None`. Turbo рядом с `whisper_worker.py` → `None`.
  - Свой Python → `OtherSettings { fields: ["Python для Whisper"] }`; своя папка и модель `medium` → `["Модель распознавания", "Папка с библиотеками NVIDIA"]`. `large-v3-turbo` по имени - как `auto`.
  - Своя папка, работает `large-v3-turbo` или `large-v3` на видеокарте → `None`.
  - Идёт слушание или распознавание запускается → `locked: true`.
  - Turbo скачана, а в поле уже своя папка → `OtherSettings`, `wants_a_start == false`: загрузка дошла до конца, но Turbo не включается.
- [ ] **Step 2: Тесты карточки в главном окне.** После `dismiss()` у `Offer`, `Refused` и `DownloadFailed` `card == false`, а этап в настройках остаётся (`DownloadFailed` становится `Offer`). Отказ видеокарты виден до "Понятно" или до закрытия; после нового `open` - только в настройках. Удаление оставляет `Offer` с `card: false`. Загрузка, начатая из настроек, видна и в главном окне.
- [ ] **Step 3: Тесты запуска** (`start` с поддельным `launch`).
  - Turbo готова → `launch` получает папку `nvidia-12.9.2.10`, `ways == "int8_float16,int8_float32"` и модель `"auto"`. Запомнен второй способ → он стоит первым.
  - Сбой `CardMemory` → второй вызов без видеокарты, с `"auto"`; итог успешен; `Failed { reason: "Не хватило памяти видеокарты. Закрой игры и другие программы, которые её занимают.", again: false }`, `card: true`. Следующий `start` видеокарту не пробует, после `retry()` пробует, после нового `open` тоже.
  - Модель по имени `large-v3-turbo` после сбоя или выключения → на процессоре `"auto"`.
  - `NoPackage`, `NoLibrary`, `NoPython`, `NoWorker`, `NotStarted`, `DiedAtOnce` → второго вызова нет, ошибка отдаётся как есть, Turbo неисправной не считается.
  - Файл библиотеки пропал или короче, а в `turbo.json` `installed: true` → `launch` сразу без видеокарты, `Failed { reason: "Файлы Turbo повреждены.", again: true }`.
  - `let_down(None)` после работы на Turbo → "Видеокарта не ответила. Подробности записаны в журнал."; после работы на процессоре ничего не меняется.
- [ ] **Step 4: Тесты текстов причин** - пять строк таблицы из раздела 5 замысла. `NoMemory` → "Не хватило памяти, чтобы загрузить модель. Закрой лишние программы." (слова основного замысла: видеокарта тут ни при чём).
- [ ] **Step 5: Тесты `allows`** - по таблицам разделов 6 и 7; при `locked` разрешено только `Cancel`.
- [ ] **Step 6: Запустить.** `cargo test … turbo::` Expected: не собирается, модуля нет. Потом код и `test result: ok`.

---

### Task 4: Запуск на библиотеках приложения и короткие запуски Python

**Files:**
- Modify: `src-tauri/src/transcription.rs`, `src-tauri/src/recognition.rs` (`Places.graphics_card: PathBuf`)
- Create: `src-tauri/src/graphics_card.rs`

**Interfaces:**
- Consumes: `turbo::{Graphics, GraphicsCard}`, ключ `--ways` из задачи 1, ответы `graphics_card.py` из задачи 2.
- Produces: `Start.graphics: Option<&'a Graphics>`; `WarmupResult.way: Option<String>`; `Transcriber::failure(&self) -> Option<StartFailure>` - почему процесс перестал работать; `Transcriber::model(&self) -> &str`.
- Produces: `graphics_card::ask(tools: &Tools) -> Option<GraphicsCard>`, `graphics_card::unpack(tools: &Tools, archive: &Path, folder: &Path) -> Result<(), Failure>`, `Tools { python, cache, script }`. `Failure` - из `model_download`.

- [ ] **Step 1: Тесты строки запуска.** С `graphics`: `--cuda-lib-dir <папка> … --ways int8_float16,int8_float32`; поле `cuda` настроек при этом не читается. Без `graphics` строка прежняя.
- [ ] **Step 2: Тесты `failure`** на настоящем маленьком процессе, как уже сделано для причин запуска: ошибка фразы с `code: card_memory` → `Cause::CardMemory`; процесс молчит → `Cause::NoAnswer`; здоровый процесс → `None`.
- [ ] **Step 3: Тесты `ask` и `unpack`** на подставном сценарии Python: видеокарта; `no_card`; мусор вместо JSON; процесс висит → `None` через 10 с (в тесте предел меньше), процесс остановлен; `wrong_sum` → `Failure::WrongSum`; `no_space` → `Failure::NoSpace`; остальное → `Failure::NotWritten`. Нет `%SystemRoot%\System32\nvcuda.dll` → процесс не запускается.
- [ ] **Step 4: Запустить, увидеть падение, написать код, запустить.** Expected: `test result: ok`.

---

### Task 5: Порядок установки

**Files:**
- Create: `src-tauri/src/turbo_install.rs`
- Modify: `src-tauri/src/model_download.rs` (`Download.also: u64` - сколько ещё ляжет на диск после этой загрузки)

**Interfaces:**
- Consumes: `Download::{run, saved, remove}`, `turbo::{model, archive, Reason}`.
- Produces:

```rust
pub enum Step { Loading { saved: u64, retrying: bool }, Checking, CheckingCard }
pub enum End { Ready { way: String }, Cancelled, Failed(Failure), Refused(Reason) }
pub struct Install { pub whisper: PathBuf, pub archive: Download, pub model: Download, pub way: Option<String>,
    pub unpack: Box<dyn Fn(&Path, &Path) -> Result<(), Failure> + Send + Sync>,
    pub check: Box<dyn Fn() -> Result<String, StartFailure> + Send + Sync> }
impl Install { pub async fn run(self, cancel: watch::Receiver<bool>, report: impl Fn(Step)) -> End }
/// What the card shows while it goes on and after it: in turbo.rs.
impl Turbo { pub fn step(&self, step: &Step); pub fn ended(&self, end: End) }
pub fn saved(whisper: &Path) -> u64;   // одно число для обеих частей
pub fn libraries_ready(whisper: &Path) -> bool;   // обе библиотеки, по размеру
pub fn model_ready(whisper: &Path) -> bool;       // пять файлов, по размеру
```

- [ ] **Step 1: Тесты.** Сайт - тот же подставной, что у `model_download`; `unpack` и `check` - замыкания, которые записывают вызовы.
  - `the_card_is_checked_before_the_model_comes`: порядок вызовов: архив, распаковка, проверка, модель. После распаковки архива на диске нет, папка библиотек стоит под своим именем.
  - `a_card_that_reads_wrong_costs_no_model`: `check` → `WrongText` → `Refused(WrongText)`; модель не запрошена; библиотеки удалены. С `CardMemory` библиотеки остались, повтор их не качает.
  - `one_number_covers_both_parts`: `saved` растёт от 0 до 2 174 828 879 и ни разу не падает, даже когда архив удалён.
  - `an_archive_checked_before_the_app_closed_is_not_loaded_again`: готовый архив и половина распакованного → сайт не спрошен, распаковка с начала.
  - `a_card_checked_before_is_not_checked_again`: `way: Some(..)` → `check` не вызван.
  - `the_disk_is_asked_for_everything_at_once`: места хватает на архив, но не на всё → `Failed(NoSpace)` до первого запроса.
  - `cancel_keeps_what_has_come`: `Cancelled`, `saved` прежний.
  - `the_card_follows_the_steps` (в `turbo.rs`): `Loading` → `Downloading`, `Checking`, `CheckingCard`; `Ready` → `installed` и способ в `turbo.json`, дальше `Starting` или, если идёт слушание, `Waiting`; `Cancelled` → `Offer` со скачанной частью; `Failed` → `DownloadFailed`; `Refused` → `Refused`, причина в `turbo.json`.
- [ ] **Step 2: Запустить, увидеть падение, написать код, запустить.** Папка распаковки - `nvidia-12.9.2.10.part`; имя она получает с теми же повторами 10 секунд, что и модель. Expected: `test result: ok`.

---

### Task 6: Соединить с приложением

**Files:**
- Modify: `src-tauri/src/lib.rs`, `src-tauri/src/listening.rs` (только если нужен новый случай в тестах)

**Interfaces:**
- Consumes: всё из задач 3-5.
- Produces: `Backend { turbo: Turbo, turbo_downloads: DownloadGate, … }`; команды `turbo_action(action: Action)` и `open_nvidia_license()`; `AppState.turbo` вычисляется в `snapshot()`, поэтому не устаревает.

- [ ] **Step 1: Запуск.** `launch_whisper` идёт через `turbo.start`. В `prepare_audio` после закрытия прежнего процесса - `turbo.remove_if_asked()`, после удачного запуска - один вопрос о видеокарте в отдельном потоке, если `!turbo.card_asked()` и встроенный Python на месте.
- [ ] **Step 2: Слушание.** `LiveWhisper::restart` сначала говорит `turbo.let_down(broken.failure())`, потом запускает. `end_listening` готовит распознавание заново, если `whisper_gave_up` или `turbo.wants_a_start`.
- [ ] **Step 3: Включение после загрузки.** Решение "слушание не идёт" и `audio_ready = false` - под одним замком `view` (`AppState::recognition_may_restart(&mut self) -> bool`), иначе слушание могло бы начаться между ними. Тест: слушание идёт → `false`, `audio_ready` не тронут; не идёт → `true`, `audio_ready == false`.
- [ ] **Step 4: Команда.** `turbo_action` ничего не делает, если `view.allows(action)` ложно. `Install` и `DownloadAgain` берут `turbo_downloads.begin()`; второе нажатие не начинает вторую загрузку. `DownloadAgain` сначала удаляет ту часть, которую назвала причина. `install_recognition` отменяет загрузку Turbo: одновременно идёт одна. `update_settings` не меняется, поэтому настройки действуют сразу. `shutdown` отменяет обе загрузки.
- [ ] **Step 5: Проверка видеокарты.** `check` из задачи 5: второй процесс с `graphics` и моделью, которая сейчас работает (`Transcriber::model`); рабочий процесс не трогается.
- [ ] **Step 6: Журнал.** `[распознавание]`: `видеокарта` (название, память, номер, CUDA драйвера), `проверка видеокарты` (исход, способ, длительность), `Turbo не запустилась` (причина и исходный текст), `Turbo включена`, `выключена`, `удалена`. Загрузку пишет прежний код.
- [ ] **Step 7: Все тесты Rust.** Expected: `test result: ok`, предупреждений нет. В Linux тоже.

---

### Task 7: Карточка и блок в настройках

**Files:**
- Create: `src/turbo.ts`, `src/turbo-panel.tsx`, `src/turbo.test.mjs`, `tools/browser-check/turbo.spec.mjs`
- Modify: `src/recognition.ts`, `src/recognition-card.tsx`, `src/app.tsx`, `src/settings-dialog.tsx`, `src/types.ts`, `src/styles.css`, `src/testing/entry.tsx`

**Interfaces:**
- Consumes: `AppState.turbo` (`View` из задачи 3), команды `turbo_action { action }` и `open_nvidia_license`.
- Produces: `turboCard(turbo: TurboView): CardView<TurboAction>`, `turboBlock(turbo: TurboView): CardView<TurboAction>`; `CardView.progress` получает готовую строку `text`; `RecognitionCard` рисует любую `CardView` и знает, чья она (`label`).

- [ ] **Step 1: Тесты текстов** (`node --test`). Каждая строка таблиц из разделов 6 и 7 замысла: заголовок, причина, кнопки по порядку. Главная кнопка - скачать, продолжить, повторить или включить. Числа: `saved` 950 000 000 → "Скачано 0,9 из 2,2 ГБ." и "Продолжить загрузку · 1,3 ГБ"; 99 000 000 → "Скачать Turbo · 2,2 ГБ"; всё скачано → "Продолжить загрузку" без числа.
- [ ] **Step 2: Тесты в браузере.**
  - Карточка установки и карточка Turbo сразу → видна только первая. Идёт слушание → карточки Turbo нет, после слушания есть.
  - "Скачать Turbo · 2,2 ГБ" → `turbo_action {action:'install'}`; двойной щелчок не отменяет загрузку; "Не сейчас" → `dismiss`.
  - "лицензия NVIDIA" → `open_nvidia_license`.
  - Настройки: блок под полем папки NVIDIA; кнопки не нажимаются при `locked`, "Отменить" нажимается; "Удалить · 2,4 ГБ" спрашивает "Удалить Turbo? Чтобы вернуть её, придётся снова скачать 2,2 ГБ." и только потом шлёт `remove`; `turbo: null` → блока нет и пояснение поля прежнее.
  - Из окна с клавиатуры: фокус остаётся на карточке при смене этапа.
- [ ] **Step 3: Запустить, увидеть падение, написать код, запустить.** Вид - тот же, что у карточки установки. Expected: `fail 0`, пустой вывод `tsc`, все `passed`. Снимки экрана: предложение, загрузка, отказ, блок в настройках, наименьшее окно 900x650.

---

### Task 8: README и лицензии

**Files:**
- Modify: `README.md`, `README-build.md`

- [ ] **Step 1: README.** Раздел "Turbo для видеокарт NVIDIA": кому подходит, сколько качается и занимает, что будет при сбое, как выключить и удалить, 1,2 ГБ памяти видеокарты, пока приложение открыто, расход батареи. Правки раздела основной работы, который говорит, что видеокарту включает только своя папка. Лицензии: Turbo - MIT, запись - CC BY 4.0 с автором, cuBLAS - лицензия NVIDIA, приложение её не раздаёт.
- [ ] **Step 2: README-build.** Новые файлы, ключ `--ways`, тесты `test_graphics_card`.
- [ ] **Step 3: Проверка.** Все числа сверены с кодом, ссылки открываются, знаки в новых строках - только `-` и прямые кавычки.

---

### Task 9: Проверка на видеокарте

Нужны питание от сети и батарея от 30 %. Сборка со своим именем (`identifier`, `productName`), чтобы не видеть установленное приложение и комнаты.

- [ ] **Step 1: Установка по кнопке.** Предложение появляется после `small`. Пакет cuBLAS скачивается с PyPI целиком. Turbo: первые мегабайты с Hugging Face, отмена, потом файлы с этого диска в папку `large-v3-turbo.part`, "Продолжить загрузку" - приложение сверяет суммы и включает Turbo.
- [ ] **Step 2: Во время загрузки** идёт расшифровка настоящей фразы; начатое слушание не прерывается концом загрузки, Turbo включается после него.
- [ ] **Step 3: Поломки.** Удалён `cublasLt64_12.dll`; файл обрезан; файл той же длины с чужим содержимым; видеокарта скрыта (`CUDA_VISIBLE_DEVICES=-1`); процесс остановлен посреди слушания. Каждый раз текст фразы есть, распознавание на процессоре, причина верна, в журнале исходный текст.
- [ ] **Step 4: Скорость и тексты.** 51 фраза: отличаются от текстов 19 декабря не больше трёх, половина фраз быстрее 0,3 с. Второй способ (`int8_float32`) тоже.
- [ ] **Step 5: Выключить, включить, удалить.** После удаления в папке `whisper` нет ни модели, ни библиотек, `small` на месте, карточка не возвращается.
- [ ] **Step 6: Чистая Windows в виртуальной машине.** Новый установщик: ни карточки, ни блока, расшифровка на процессоре работает.
- [ ] **Step 7: Уборка.** Проверочная сборка, её папки данных и скачанные файлы удалены. Установленное приложение и его данные те же, что до проверки.

После задачи 9 - независимая проверка всей ветки, как велит навык исполнения.
