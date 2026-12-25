# Расшифровка на Windows без Python - план работ

> **Для исполнителя:** обязательный навык - superpowers:subagent-driven-development или superpowers:executing-plans. Шаги отмечаются флажками (`- [ ]`).

**Цель:** на Windows 11 без Python человек ставит приложение, нажимает одну кнопку, приложение скачивает модель на 486 МБ, и расшифровка работает.

**Устройство:** Установщик кладёт рядом с приложением свой Python с пакетами Whisper. Слово `auto` в настройках означает этот Python. `whisper_worker.py` сначала загружает пакеты, потом ищет модель и называет причину неудачи одним словом. Rust переводит это слово в состояние карточки: предложить загрузку, показать ход или объяснить сбой. Модель качает сам Rust, с продолжением, отменой и проверкой суммы.

**Технологии:** Rust (Tauri 2, reqwest 0.12, tokio, sha2, `windows` 0.62), Python 3.14 (faster-whisper 1.2.1, unittest), TypeScript и React, Playwright, PowerShell 5.1, NSIS.

**Замысел:** `docs/superpowers/specs/2026-12-23-whisper-windows-setup-design.md`, одобрен 24 декабря 2026. Исполнитель читает его вместе с планом. Раздел "Чего нельзя допустить" - часть требований к каждой задаче. Тексты для человека берутся из таблиц замысла дословно.

## Общие требования

- В плане нет шагов коммита. Исполнитель не запускает `git commit` и `git push`, ничего не выпускает и не отвечает в issue. Всё это делается только по отдельной просьбе пользователя.
- Работа идёт в своей рабочей копии. Файлы основной папки проекта можно только читать.
- Файлы подключения моделей не меняются: `src/connections-dialog.tsx`, `src/connection-card.tsx`, `src/provider-panel.tsx`, `src-tauri/src/providers.rs` и папка `src-tauri/src/providers/`.
- Номер версии остаётся 0.10.0.
- Репозиторий открыт всем. В код, тесты и документы не попадают имена людей и пути с этого компьютера.
- Собранный установщик не запускается под учётной записью пользователя: он заменил бы установленное приложение.
- Скачивать можно только то, что перечислено в замысле. Новых библиотек Rust и пакетов npm нет: всё нужное уже есть в `Cargo.lock` и `package-lock.json`.
- Прежние тесты проходят. Меняются только те ожидания, что названы в задачах.
- Комментарии в коде - по-английски. Тексты для пользователя - по-русски.
- Числа из замысла: модель 486 212 372 байта в четырёх файлах; запас на диске 200 МБ; пять повторов подряд с паузами 1, 2, 4, 8 и 15 с; числа на карточке не чаще двух раз в секунду; исходный текст ошибки в журнале до 2000 знаков; потоков не больше 8; установщик не больше 135 МБ; сборка не больше чем на 5 минут дольше.
- 1 МБ на карточке - 1 000 000 байт.
- Команды проверки из корня рабочей копии:
  - Rust, Bash: `export PATH="$HOME/.cargo/bin:$PATH"; cargo test --offline --manifest-path src-tauri/Cargo.toml --lib` → `test result: ok`. Один модуль: добавить имя, например `recognition::`.
  - Python: в `src-tauri/resources` команда `C:\Python314\python.exe -X utf8 -m unittest test_whisper_worker` → `OK`.
  - Окно: `node --test src/*.test.mjs` → `fail 0`; `npx tsc --noEmit -p .` → пустой вывод.
  - Браузер: `npm run dev -- --port 1421 --strictPort`, рядом `npx playwright test` в `tools/browser-check` → все `passed`. Два прогона сразу не запускать.
  - Linux: тесты Rust и Python в WSL на копии этой рабочей папки.

## На что смотреть при проверке

Случаи, которые замысел подразумевает, но в его списке проверок их нет. Тест на каждый стоит в задаче, которой принадлежит код.

1. **В папке пользователя русские буквы и пробел.** Работает всё: Python, поиск модели, загрузка. Тесты в задачах 2, 4 и 7. В виртуальной машине пользователя зовут "Анна Тест".
2. **Сеть замолчала без ошибки:** ноутбук уснул, сменился Wi-Fi, включился VPN. Загрузка сама обрывает молчащую связь, заново читает прокси и продолжает с того же места (задача 7).
3. **Антивирус держит только что скачанный файл.** Папка не переименовывается с первого раза. Приложение пробует ещё 10 секунд, а не сообщает об ошибке (задача 7).
4. **Приложение закрыли, когда всё скачано, но не проверено.** При следующем запуске кнопка не обещает "0 МБ", а нажатие только проверяет файлы (задачи 7 и 9).
5. **Двойной щелчок по кнопке или удержанный Enter.** Первое нажатие начинает загрузку, второе не отменяет её тут же (задача 9).

## Новые файлы

| Файл | За что отвечает |
| --- | --- |
| `scripts/whisper-packages.json` | список: Python и 20 пакетов, их адреса, размеры и суммы |
| `scripts/prepare-whisper.ps1`, `scripts/check_whisper_set.py` | собрать набор и проверить его |
| `scripts/whisper-licenses/` | два текста лицензий, которых нет в пакетах |
| `src-tauri/src/recognition.rs` | где лежат части распознавания, что значит `auto`, почему запуск не удался и что об этом говорит карточка |
| `src-tauri/src/system_network.rs` | прокси и сертификаты Windows, свободное место |
| `src-tauri/src/model_download.rs` | загрузка модели |
| `src-tauri/windows/installer-hooks.nsh` | обновление и удаление папки `whisper` |
| `src/recognition.ts`, `src/recognition-card.tsx` | тексты карточки и сама карточка |
| `src/recognition.test.mjs`, `tools/browser-check/recognition.spec.mjs` | их проверки |

---

### Task 1: Чистая Windows 11 в виртуальной машине

В репозитории эта задача ничего не меняет. Все файлы лежат вне его, в отдельной папке машины.

**Файлы:** `tools\autounattend.xml`, `tools\guest.ps1` (выполняет команды внутри машины), `tools\vm.py` (запуск, снимок экрана, клавиши, мышь, команды), `clean.qcow2` (чистая машина), `work.qcow2` (рабочая копия поверх неё).

**Связи:**
- Берёт: ничего.
- Даёт задачам 3, 10 и 11: `vm.py start [--fresh]`, `vm.py stop`, `vm.py run <команда PowerShell>` → вывод и код выхода, `vm.py put <файл> <путь в машине>`, `vm.py get <путь в машине> <файл>`, `vm.py screen <файл.png>`, `vm.py click <x> <y>`, `vm.py keys <клавиши>`.

- [ ] **Шаг 1: Проверить образ.** Подпись `setup.exe` и `bootx64.efi` - "Microsoft", состояние `Valid`.
- [ ] **Шаг 2: Подготовить ответы установщику Windows.** Второй образ с `autounattend.xml`: пользователь "Анна Тест" без пароля, автоматический вход, обход проверок TPM и памяти. После входа запускается `guest.ps1`. Он опрашивает сервер `vm.py` по адресу `10.0.2.2`.
- [ ] **Шаг 3: Поставить.** QEMU в WSL, 4 ядра, 4 ГБ памяти, без окна, сеть `e1000e`, звук `intel-hda` с записью в файл `wav`. До запуска посмотреть, сколько памяти свободно. Если меньше 5 ГБ, не запускать и сказать пользователю.
- [ ] **Шаг 4: Проверить чистоту.** `vm.py run` → нет `python`, нет `C:\Windows\System32\msvcp140.dll`, нет папок Visual Studio, `$env:USERPROFILE` - `C:\Users\Анна Тест`.
- [ ] **Шаг 5: Проверить звук.** Проигрыватель Windows играет запись речи, а в файле `wav` на стороне QEMU она есть: громкость выше нуля.
- [ ] **Шаг 6: Сохранить чистую машину.** Дальше каждая проверка начинается с `vm.py start --fresh`.

Если машина не ставится, не запускается или не играет звук, работа останавливается. Запасной путь из замысла требует разрешения пользователя.

---

### Task 2: Процесс распознавания - своя папка моделей, порядок запуска, причины, потоки

**Файлы:**
- Изменить: `src-tauri/resources/whisper_worker.py`
- Тесты: `src-tauri/resources/test_whisper_worker.py`

**Связи:**
- Берёт: ничего.
- Даёт задачам 3 и 5: ключ `--models-dir <папка>` и сообщение о неудачном запуске:

```json
{"type": "error", "code": "model_broken", "message": "исходный текст, до 2000 знаков", "model": "medium", "own": false}
{"type": "error", "code": "no_package", "message": "…", "package": "numpy"}
```

`code` - одно из `no_model`, `no_package`, `no_library`, `model_broken`, `no_memory`, `other`. `model` и `own` есть только у `no_model`, `model_broken` и `no_memory`. `own` - модель лежит в `--models-dir`. Сбой посреди расшифровки остаётся без `code`, как сейчас.

```python
class StartError(RuntimeError):
    """Why recognition cannot start. `facts`: the code and what it is about; the text is for the journal."""
    def __init__(self, text, code, **facts): ...

def model_location(name, models_dir=None): ...      # the folder of the app first, if it holds model.bin
def model_failure(error, own): ...                  # 'no_model' | 'no_memory' | 'model_broken'
def pick_model(candidates, load, own=()): ...       # raises StartError
def load_packages(): ...                            # numpy, faster_whisper, onnxruntime, the voice model; raises StartError
def thread_count(cores): ...                        # as many as the cores, 8 at most; 8 when unknown
class WhisperInference:
    def __init__(self, cuda_lib_dir, choice='auto', models_dir=None): ...
```

- [ ] **Шаг 1: Написать тесты.** Прежние тесты `pick_model` и `model_location` остаются как есть.

```python
def test_the_folder_of_the_app_comes_before_the_common_one(self):
    with tempfile.TemporaryDirectory(prefix='Анна Тест ') as models:
        own = Path(models) / 'small'
        own.mkdir()
        self.assertEqual(model_location('small', models), 'small')   # an empty folder is no model
        (own / 'model.bin').touch()
        self.assertEqual(model_location('small', models), str(own))
        self.assertEqual(model_location('medium', models), 'medium')
        self.assertEqual(model_location('small'), 'small')

def test_one_word_tells_what_is_wrong_with_the_models(self):
    absent = FileNotFoundError('no snapshot')
    broken = RuntimeError("Unable to open file 'model.bin'")
    memory = RuntimeError('mkl_malloc: failed to allocate memory')

    def facts(errors, own=()):
        def load(name):
            raise errors[name]
        with self.assertRaises(StartError) as caught:
            pick_model(list(errors), load, own)
        return caught.exception.facts

    self.assertEqual(facts({'small': absent, 'medium': absent}), dict(code='no_model', model='small', own=False))
    self.assertEqual(facts({'small': absent, 'medium': broken, 'large-v3': memory}), dict(code='model_broken', model='medium', own=False))
    self.assertEqual(facts({'small': absent, 'large-v3': memory}), dict(code='no_memory', model='large-v3', own=False))
    # The model the app downloaded decides, whatever else lies on the computer.
    self.assertEqual(facts({'medium': broken, 'small': memory}, own={'small'}), dict(code='no_memory', model='small', own=True))
    # What lies in the folder of the app is never "not downloaded".
    self.assertEqual(facts({'small': absent}, own={'small'}), dict(code='model_broken', model='small', own=True))

def test_a_name_nobody_knows_is_not_found_and_a_torn_file_is_broken(self):
    self.assertEqual(model_failure(ValueError("Invalid model size 'smal', expected one of: tiny"), False), 'no_model')
    self.assertEqual(model_failure(json.JSONDecodeError('Expecting value', '', 0), False), 'model_broken')
    self.assertEqual(model_failure(MemoryError(), False), 'no_memory')

def test_the_processor_gets_no_more_threads_than_it_has_cores(self):
    self.assertEqual([thread_count(cores) for cores in (None, 1, 4, 8, 16)], [8, 1, 4, 8, 8])
```

  Новый класс `StartTests` запускает настоящий процесс, как это делает приложение, и посылает ему `warmup`. Общая папка моделей пустая: `HF_HUB_CACHE` указывает на временную папку.

```python
def test_without_a_model_the_worker_says_so_after_loading_every_package(self):      # code no_model, own False
def test_a_torn_model_in_the_folder_of_the_app_is_named(self):                      # small/model.bin = b'junk' → model_broken, 'small', True
def test_a_missing_package_is_named(self):                                          # python -S → no_package, package 'numpy'
def test_a_library_that_does_not_load_is_told_before_the_search_for_a_model(self):
    # PYTHONPATH holds onnxruntime/__init__.py: raise ImportError('DLL load failed while importing onnxruntime_pybind11_state')
    # → no_library, though no model is there either
```

- [ ] **Шаг 2: Запустить** → не импортируется `StartError`.
- [ ] **Шаг 3: Написать код.**
  - `no_model`: `FileNotFoundError`, `HFValidationError` (по имени класса) и `ValueError` со словами `Invalid model size`. `no_memory`: `MemoryError` или слова `out of memory`, `failed to allocate`, `bad alloc` без учёта больших букв. Остальное - `model_broken`. Для своей папки `no_model` не бывает.
  - Какую модель назвать: сначала неоткрывшуюся из папки приложения, потом первую неоткрывшуюся, потом первую по порядку.
  - `warmup` вызывает `load_packages` до `pick_model`. `ModuleNotFoundError` → `no_package` с первым словом имени, любая другая ошибка загрузки → `no_library`.
  - `model_name` остаётся именем (`small`), а не путём: по нему выбирается способ расшифровки.
- [ ] **Шаг 4: Запустить** весь файл → `OK`. Время первой фразы не меряется: замысел уже содержит этот замер.

---

### Task 3: Набор Python, установщик с ним и четыре первые проверки

**Файлы:**
- Создать: `scripts/whisper-packages.json`, `scripts/prepare-whisper.ps1`, `scripts/check_whisper_set.py`, `scripts/whisper-licenses/ctranslate2.txt`, `scripts/whisper-licenses/tokenizers.txt`
- Изменить: `src-tauri/tauri.installer.conf.json`, `Build.ps1`

**Связи:**
- Берёт: `--models-dir` и `code` (2); `vm.py` (1).
- Даёт: папку `vendor\whisper` с `python.exe` и пометкой `set.json`; в установленном приложении - `whisper\` с тем же содержимым. По `set.json` установщик узнаёт свою папку (10).

- [ ] **Шаг 1: Список.** Для Python и каждого из 20 пакетов из таблицы замысла: `name`, `version`, `url`, `size`, `sha256`. Адреса - `www.python.org` и `files.pythonhosted.org`.
- [ ] **Шаг 2: Проверка набора** `check_whisper_set.py <whisper_worker.py> <пустая папка>`. Её запускает Python из набора. Она вызывает `WhisperInference(None, 'auto', <пустая папка>).warmup()` и печатает строку на каждую беду:
  - ответ не `no_model`;
  - загруженная библиотека лежит не в наборе и не в `%SystemRoot%`;
  - библиотека с именем `msvcp*`, `vcruntime*`, `concrt*` или `vcomp*` взята из `%SystemRoot%`, а не из набора.
  Код выхода 0, только если бед нет.
- [ ] **Шаг 3: Сценарий** `prepare-whisper.ps1 [-Force]`, PowerShell 5.1, только знаки ASCII.
  - Скачивает в `vendor\whisper-downloads`. Файл с верной суммой второй раз не качается. Неверная сумма → файл удаляется, сценарий останавливается и называет его.
  - Собирает в `vendor\whisper.new`: Python; `Lib\site-packages`; `msvcp140.dll` и `msvcp140_1.dll` рядом с `python.exe`; `python314._pth` со строками `python314.zip`, `.`, `Lib\site-packages`; пустой `av.py`; два текста лицензий в папки `*.dist-info` своих пакетов. Убирает `pythonw.exe`, `tests`, `test`, `__pycache__`.
  - Проверяет подпись `python.exe`, `python314.dll` (Python Software Foundation) и двух библиотек Microsoft.
  - Запускает проверку из шага 2 в окружении, где есть только `SystemRoot`, `PATH` с папками Windows, `TEMP` и `USERPROFILE` на пустую папку.
  - Пишет `set.json`: сумма списка вместе со сценарием, версии. Потом заменяет `vendor\whisper`.
  - Если `set.json` подходит к списку, выходит сразу.
- [ ] **Шаг 4: Проверить отказы.** Испорченный файл в `vendor\whisper-downloads` → качается заново. Неверная сумма в копии списка → остановка с именем файла. Из готового набора убран `msvcp140_1.dll` → проверка из шага 2 не проходит. Повторный запуск без изменений → меньше 5 с, сеть не нужна.
- [ ] **Шаг 5: Сборка.** В `resources` установщика - `"../vendor/whisper/": "whisper/"`. `Build.ps1 -Installer` сам вызывает сценарий. `Build.ps1` без `-Installer` кладёт набор в `<папка сборки>\whisper`, если он готов, иначе предупреждает. Прежнюю `whisper` в папке сборки он удаляет только с `set.json` внутри. Последняя строка вывода говорит, есть ли в папке свой Python.
- [ ] **Шаг 6: Собрать установщик** и записать размер, время подготовки набора и время упаковки. Размер ≤ 135 МБ, прибавка ко времени ≤ 5 минут.
- [ ] **Шаг 7: Набор на чистой Windows.** `vendor\whisper`, `whisper_worker.py`, модель и запись речи кладутся в машину. Процесс отвечает `ready`, `warmup`, `result`, текст записи верный. Библиотеки только из набора и Windows. Записать время первого запуска: если `warmup` дольше 60 с, в задаче 5 поднять ожидание с 90 с до трёхкратного времени.
- [ ] **Шаг 8: Тексты.** 30 записей с речью, `small`, процессор. Python ноутбука дважды, набор один раз. Слова без знаков и больших букв. Набор подходит, если расходится с ноутбуком не больше, чем два прогона ноутбука между собой, или если ошибок против верного текста у него не больше.

**Остановка:** если шаг 6, 7 или 8 не прошёл, следующие задачи не начинаются, пользователь узнаёт об этом сразу.

---

### Task 4: Настройки `auto`, прежние пути, ключи запуска

**Файлы:**
- Создать: `src-tauri/src/recognition.rs`
- Изменить: `src-tauri/src/core.rs` (`Settings`), `src-tauri/src/transcription.rs` (`launch_plan`, `Transcriber::new`), `src-tauri/src/lib.rs` (`Backend.worker_path`, `launch_whisper`, `run`)

**Связи:**
- Берёт: `--models-dir` (2), папку `whisper` (3).
- Даёт:

```rust
// recognition.rs
/// The word in the settings that leaves the choice to the app.
pub const AUTO: &str = "auto";
pub fn is_auto(setting: &str) -> bool;                  // trimmed, any case
/// Where the parts of recognition lie. `Backend` holds it instead of `worker_path`.
pub struct Places {
    pub python: PathBuf,           // the Python that came with the app
    pub worker: PathBuf,
    pub models: Option<PathBuf>,   // the app's own models; None in Linux
    pub cache: PathBuf,            // compiled files of the built-in Python
}
/// The Python to start and whether it is the built-in one. In Linux a setting is always a path.
pub fn python(setting: &str, places: &Places) -> (PathBuf, bool);
/// Without the `\\?\` that Tauri puts before its folders.
pub fn plain(path: PathBuf) -> PathBuf;

// transcription.rs
/// Everything the worker starts with.
pub struct Start<'a> { pub python: &'a Path, pub built_in: bool, pub cache: &'a Path, pub worker: &'a Path,
                       pub cuda: &'a str, pub models: Option<&'a Path>, pub model: &'a str }
pub fn has_nvidia_libraries(folder: &Path) -> bool;     // nvidia/cublas/bin and nvidia/cudnn/bin
fn arguments(start: &Start, cuda: Option<&Path>) -> Vec<OsString>;
impl Transcriber { pub fn new(start: &Start) -> Result<Self, String>; }   // the error type changes in task 5

// core.rs
impl Settings {
    /// Paths the app once wrote by itself give way to `auto` where nothing lies behind them. True: something changed.
    pub fn forget_old_paths(&mut self, is_file: impl Fn(&Path) -> bool, has_nvidia: impl Fn(&Path) -> bool) -> bool;
}
```

- [ ] **Шаг 1: Тесты в `core.rs`** (Windows; в Linux `defaults` не меняется, `forget_old_paths` ничего не делает).

```rust
#[test]
fn windows_starts_with_the_built_in_python_and_without_a_graphics_card() {
    let settings = Settings::defaults(Path::new("C:/test"));
    assert_eq!((settings.python_path.as_str(), settings.cuda_lib_path.as_str()), ("auto", "auto"));
    assert!(settings.validate().is_ok());
}
#[test]
fn only_paths_the_app_wrote_itself_give_way() {
    const PYTHON: &str = r"C:\Python314\python.exe";
    const NVIDIA: &str = r"D:\work\identityproxy-feasibility-check/whisper/cuda-libs";   // the app mixed the slashes
    let after = |python: &str, nvidia: &str, there: bool| {
        let mut settings = Settings::defaults(Path::new("C:/test"));
        (settings.python_path, settings.cuda_lib_path) = (python.into(), nvidia.into());
        let changed = settings.forget_old_paths(|_| there, |_| there);
        (changed, settings.python_path, settings.cuda_lib_path)
    };
    assert_eq!(after(PYTHON, NVIDIA, false), (true, "auto".into(), "auto".into()));
    assert_eq!(after(PYTHON, NVIDIA, true), (false, PYTHON.into(), NVIDIA.into()));
    let own = (r"D:\my\python.exe", r"D:\nvidia");
    assert_eq!(after(own.0, own.1, false), (false, own.0.into(), own.1.into()));
    assert!(!after("auto", "auto", false).0);
}
#[test]
fn version_0_10_0_reads_the_new_file() {
    let file = serde_json::to_value(Settings::defaults(Path::new("C:/test"))).unwrap();
    // An empty path makes it drop every setting.
    for field in ["pythonPath", "cudaLibPath", "antigravityPath", "claudePath"] {
        assert!(file[field].as_str().is_some_and(|path| !path.is_empty()), "{field}");
    }
}
```

- [ ] **Шаг 2: Тесты в `recognition.rs` и `transcription.rs`.**

```rust
#[test]
fn a_path_loses_the_long_form() {
    let plain = |path: &str| plain(path.into()).to_string_lossy().into_owned();
    assert_eq!(plain(r"\\?\C:\Users\Анна Тест\x"), r"C:\Users\Анна Тест\x");
    assert_eq!(plain(r"\\?\UNC\server\share\x"), r"\\server\share\x");
    assert_eq!(plain("/usr/lib/x"), "/usr/lib/x");
}
#[cfg(windows)]
#[test]
fn auto_is_the_python_of_the_app() {
    // places.python = C:\app\whisper\python.exe
    for word in ["auto", " AUTO "] { assert_eq!(python(word, &places), (places.python.clone(), true)); }
    assert_eq!(python(r"D:\my\python.exe", &places), (PathBuf::from(r"D:\my\python.exe"), false));
}
// transcription.rs; `line` joins the arguments with |
#[test]
fn the_built_in_python_keeps_its_compiled_files_out_of_the_app() {
    assert_eq!(line(&built_in), "-X|utf8|-X|pycache_prefix=cache|-u|worker.py|--models-dir|models|--model|auto");
    // One's own Python starts as before, only with the folder of models.
    assert_eq!(line(&own), "-X|utf8|-u|worker.py|--models-dir|models|--model|auto");
    assert_eq!(line(&linux), "-X|utf8|-u|worker.py|--model|auto");
}
#[cfg(windows)]
#[test]
fn without_a_chosen_nvidia_folder_nothing_is_said_about_the_graphics_card() {
    // cuda: "auto" → Ok(Launch { cuda: None, notice: None })
}
```

  Прежние три теста `launch_plan` переходят на `Start`, их ожидания не меняются.
- [ ] **Шаг 3: Запустить** → не собирается.
- [ ] **Шаг 4: Написать код.** `run()`: `whisper\python.exe` в папке приложения, а без неё - `vendor\whisper\python.exe` проекта; пути через `plain`; `models` и `cache` - `whisper\models` и `whisper\cache` в `app_local_data_dir()`. Если `forget_old_paths` что-то поменял, файл настроек сохраняется сразу после создания `Backend`; ошибка записи не мешает запуску.
- [ ] **Шаг 5: Проверить.** Rust → всё проходит. Настоящий набор: `WWT_TEST_PYTHON=<vendor\whisper\python.exe>` с тестом `a_recording_goes_through_phrase_splitting_and_whisper` → текст записи.

---

### Task 5: Почему распознавание не запустилось: причины, тексты, "Повторить"

**Файлы:**
- Изменить: `src-tauri/src/recognition.rs`, `transcription.rs`, `listening.rs`, `journal.rs`, `core.rs` (`AppState`), `lib.rs` (`prepare_audio`, `LiveWhisper::restart`, команды)

**Связи:**
- Берёт: сообщение об ошибке (2), `Places`, `Start` (4).
- Даёт:

```rust
// recognition.rs
/// Why recognition did not start. The window gets the words of `card`, the journal gets `raw`.
#[derive(Clone, Debug, PartialEq)]
pub struct StartFailure { pub cause: Cause, pub raw: String }
#[derive(Clone, Debug, PartialEq)]
pub enum Cause {
    NoPython, NoWorker,
    /// The system did not start the process.
    NotStarted,
    /// The process ended before its first message.
    DiedAtOnce,
    NoPackage(String), NoLibrary, NoModel(String),
    /// `own`: the model the app downloaded.
    ModelBroken { model: String, own: bool }, NoMemory { model: String, own: bool },
    NoAnswer, NoDevices, Other,
}
/// The cause in an error message of the worker. Without a code, or with an unknown one: Other.
pub fn cause_of(message: &Value) -> Cause;

/// What the card in the window shows. None in `AppState`: no card.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "stage", rename_all = "camelCase")]
pub enum Card {
    /// `unopened`: another model is on this computer but did not open.
    Offer { unopened: Option<String>, saved: u64, total: u64 },
    Downloading { saved: u64, total: u64, retrying: bool },
    Checking, Starting,
    DownloadFailed { reason: String, saved: u64, total: u64 },
    StartFailed { reason: String, remedy: Option<Remedy> },
}
/// The second button of a failed start.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Remedy { BuiltInPython, Settings, DownloadAgain, Journal }

/// What the words depend on besides the cause.
pub struct Facts<'a> { pub linux: bool, pub built_in: bool, pub python: &'a Path, pub choice: &'a str, pub saved: u64, pub total: u64 }
pub fn card(failure: &StartFailure, facts: &Facts) -> Card;

/// One start at a time. A start asked for meanwhile runs right after it. Replaces `audio_initializing`.
#[derive(Default)]
pub struct StartGate { /* … */ }
impl StartGate {
    pub fn begin(&self) -> bool;     // false: one is running and will run once more
    pub fn end(&self) -> bool;       // true: start again
    pub fn running(&self) -> bool;
}

// transcription.rs: Transcriber::new and warmup return Result<_, StartFailure>; transcribe_channel is unchanged
// journal.rs
pub const RAW: &str = "подробности";     // the value under this key keeps 2000 letters instead of 300
// core.rs: AppState.recognition: Option<Card>, sent to the window as `recognition`
impl AppState {
    pub fn recognition_starts(&mut self);              // audio_ready = false; a card that is shown turns into Starting
    pub fn recognition_failed(&mut self, card: Card);  // audio_ready = false; the card, never the red bar
}
```

Какая карточка у какой причины. "Строка" - строка таблицы "Запуск" в разделе 6 замысла, текст дословно.

| Причина | Когда | Карточка |
| --- | --- | --- |
| `NoModel`; `ModelBroken` и `NoMemory` с `own: false` | Windows, в настройках `auto` или `small` | `Offer`, у двух последних `unopened` - имя модели |
| `NoPython`, `NoPackage`; `NoModel` и `ModelBroken` при `auto` или `small` | Linux | строка "Linux", без второй кнопки |
| `NoModel` | другая модель в настройках | "Нет модели, названной в настройках", `Settings` |
| `ModelBroken`, `own: false` | другая модель в настройках | "Модель, названная в настройках, не открывается", `Settings` |
| `ModelBroken`, `own: true` | всегда | "Модель приложения не открывается", `DownloadAgain` |
| `NoMemory` | остальные случаи | "Не хватило памяти" |
| `NoPython`, `NoPackage`, `NoLibrary` | свой Python в Windows | свои строки, `BuiltInPython` |
| `NoPython`, `NoPackage`, `NoLibrary`, `DiedAtOnce` | встроенный Python | "Во встроенном наборе нет файла…" |
| `NoWorker` | всегда | "Во встроенном наборе нет файла…" |
| `NotStarted` | Windows | "Windows не запустила процесс" |
| `NoAnswer` | всегда | "Процесс не ответил вовремя", `Journal` |
| `NoDevices` | Windows; в Linux вместо текста строки - `raw`, он уже русский | "Windows не отдала список…", `Journal` |
| остальное | | "Другое", `Journal` |

- [ ] **Шаг 1: Тесты в `recognition.rs`.** По одному утверждению на каждую строку таблицы выше и на каждый `code`. Отдельно:

```rust
#[test]
fn a_model_that_did_not_open_is_named_in_the_offer() {
    let card = card(&failure(Cause::ModelBroken { model: "large-v3-turbo".into(), own: false }), &facts("auto", 212_000_000));
    assert_eq!(card, Card::Offer { unopened: Some("large-v3-turbo".into()), saved: 212_000_000, total: 486_212_372 });
}
#[test]
fn no_word_of_the_raw_text_reaches_the_window() {
    // every cause with raw "Traceback: No module named 'numpy'", Windows, both Pythons, "auto" and "medium"
    assert!(!serde_json::to_string(&card).unwrap().contains("Traceback"), "{cause:?}");
}
#[test]
fn the_window_reads_the_card_by_its_stage() {
    assert_eq!(serde_json::to_value(Card::StartFailed { reason: "x".into(), remedy: Some(Remedy::BuiltInPython) }).unwrap(),
        json!({"stage": "startFailed", "reason": "x", "remedy": "builtInPython"}));
}
#[test]
fn a_start_asked_for_meanwhile_runs_after_the_one_that_runs() {
    let gate = StartGate::default();
    assert!(gate.begin() && !gate.begin() && !gate.begin());
    assert!(gate.end() && !gate.running());
    assert!(gate.begin() && !gate.end());
}
```

- [ ] **Шаг 2: Тест в `transcription.rs`.** Вместо Python - сам файл тестов: на ключ `-X` он пишет ошибку и сразу выходит.

```rust
#[test]
fn what_the_process_wrote_before_its_end_goes_to_the_journal() {
    let failure = Transcriber::new(&start_with(&std::env::current_exe().unwrap())).err().unwrap();
    assert_eq!(failure.cause, Cause::DiedAtOnce);
    assert!(failure.raw.contains("101") && failure.raw.contains('X'), "{}", failure.raw);   // the exit code and the text
}
```

  `a_missing_python_or_worker_is_named_in_the_message` теперь ждёт `NoPython` и `NoWorker`, путь - в `raw`.
- [ ] **Шаг 3: Тесты в `journal.rs`, `core.rs`, `listening.rs`.**

```rust
#[test]
fn only_the_raw_text_may_be_long() {
    let line = format_line(now, Part::Whisper, "не запустился", &[("причина", "ж".repeat(400)), (RAW, "щ".repeat(2500))]);
    assert_eq!((line.matches('ж').count(), line.matches('щ').count()), (300, 2000));
}
#[test]
fn a_failed_start_is_told_by_the_card_alone() {
    view.recognition_starts();
    assert_eq!(view.recognition, None, "при обычном запуске карточка не мелькает");
    view.recognition_failed(card.clone());
    assert_eq!((view.audio_ready, view.error.clone(), view.recognition.clone()), (false, None, Some(card)));
    view.recognition_starts();
    assert_eq!(view.recognition, Some(Card::Starting));
    view.recognition_ready("small", None);
    assert_eq!((view.audio_ready, view.recognition.clone()), (true, None));
}
```

  В `listening.rs` все ожидания "Whisper не запускается: …" и "Whisper падает снова и снова: …" становятся одной строкой: "Слушание остановлено: распознавание перестало работать." С несохранённой комнатой после неё идёт "Не удалось сохранить комнату: нет места".
- [ ] **Шаг 4: Запустить** → не собирается.
- [ ] **Шаг 5: Написать код.**
  - Поток ошибок процесса читается всегда, хранятся последние 2000 знаков. В `raw` - сообщение процесса, код выхода и этот хвост.
  - `prepare_audio`: `recognition_starts`, потом устройства (`NoDevices`), потом запуск. Неудача → `recognition_failed(card(…))` и строка журнала с кодом причины и `RAW`. В конце, если `gate.end()`, запуск идёт ещё раз. До задачи 8 в `Facts` стоят `saved: 0` и `total: 486_212_372`.
  - `LiveWhisper::restart` отдаёт `raw`: он идёт только в журнал.
  - Команды `retry_recognition` (запускает распознавание, если оно не работает и не запускается) и `use_built_in_python` (пишет `auto` в `python_path`, сохраняет, запускает; при ошибке записи возвращает прежний путь).
- [ ] **Шаг 6: Проверить.** Rust в Windows и Linux → всё проходит.

---

### Task 6: Сеть как у браузера и место на диске

**Файлы:**
- Создать: `src-tauri/src/system_network.rs`
- Изменить: `src-tauri/Cargo.toml` (`rustls` как прямая зависимость той же версии; у `windows` - `Win32_Networking_WinHttp`, `Win32_Storage_FileSystem`)

**Связи:**
- Берёт: ничего.
- Даёт:

```rust
/// The proxy from the settings of Windows, as Windows keeps it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowsProxy { pub servers: String, pub bypass: String }
impl WindowsProxy { pub fn for_url(&self, url: &Url) -> Option<Url>; }   // None: go directly
/// A client that reaches the network as a browser does: through the proxy of Windows, with its certificates.
pub fn client() -> Result<reqwest::Client, String>;
/// Free bytes on the disk of `folder`, which may not exist yet. None: unknown, always so in Linux.
pub fn free_space(folder: &Path) -> Option<u64>;
```

- [ ] **Шаг 1: Тесты.**

```rust
#[test]
fn the_proxy_is_read_as_windows_writes_it() {
    const HUB: &str = "https://huggingface.co/x";
    // through(servers, bypass, url) -> Option<String>
    for servers in ["127.0.0.1:8080", "http://127.0.0.1:8080", "http=127.0.0.1:1;https=127.0.0.1:8080;socks=127.0.0.1:3"] {
        assert_eq!(through(servers, "", HUB).as_deref(), Some("http://127.0.0.1:8080/"), "{servers}");
    }
    for servers in ["", "http=127.0.0.1:1", "socks=127.0.0.1:3", "не адрес"] { assert_eq!(through(servers, "", HUB), None, "{servers}"); }
}
#[test]
fn sites_from_the_exceptions_go_directly() {
    for bypass in ["huggingface.co", "*.co", "localhost;HuggingFace.co", "hugging*"] { assert_eq!(through(PROXY, bypass, HUB), None, "{bypass}"); }
    for bypass in ["", "<local>", "localhost;127.*", "face.co"] { assert!(through(PROXY, bypass, HUB).is_some(), "{bypass}"); }
    assert_eq!(through(PROXY, "<local>", "http://server/x"), None);
}
#[cfg(windows)]
#[test]
fn a_client_is_made_from_this_windows() {
    assert!(!windows_certificates().is_empty());
    client().unwrap();
    assert!(free_space(&std::env::temp_dir().join("нет такой папки/и такой")).unwrap() > 0);
}
```

- [ ] **Шаг 2: Запустить** → не собирается.
- [ ] **Шаг 3: Написать код.** Прокси - `WinHttpGetIEProxyConfigForCurrentUser`, сценарий автонастройки пропускается. Сертификаты - хранилище `ROOT`; тот, что `rustls::RootCertStore::add` не принял, пропускается: один плохой сертификат не должен закрыть всю сеть. Возможности `system-proxy` и `rustls-tls-native-roots` у `reqwest` не включать: они изменили бы связь с сервисами моделей. Прокси только вида SOCKS не поддерживается.
- [ ] **Шаг 4: Проверить** → Rust проходит, в `Cargo.lock` нет новых пакетов.

---

### Task 7: Загрузка модели

**Файлы:** создать `src-tauri/src/model_download.rs` (внутри - сервер-подмена для тестов)

**Связи:**
- Берёт: `free_space`, `client` (6), `journal::RAW` (5).
- Даёт:

```rust
pub struct ModelFile { pub name: String, pub bytes: u64, pub sha256: String }
pub struct Model { pub name: String, pub files: Vec<ModelFile>, pub sources: Vec<String> }
/// The model the button downloads. A second address, when there is one, goes into `sources`.
pub fn small() -> Model;
impl Model { pub fn total(&self) -> u64; }

pub struct Timing { pub pauses: Vec<Duration>, pub connect: Duration, pub silence: Duration, pub report: Duration, pub rename: Duration }
// Default: 1, 2, 4, 8, 15 s; 10 s to connect; 30 s without a byte; a report every 0.5 s; 10 s to rename
pub struct Download {
    pub folder: PathBuf,           // the app's folder of models
    pub model: Model,
    pub client: Box<dyn Fn() -> Result<reqwest::Client, String> + Send + Sync>,   // asked anew before every pass
    pub free_space: fn(&Path) -> Option<u64>,
    pub timing: Timing,
}
pub enum Step { Loaded { saved: u64 }, Retrying { saved: u64 }, Checking }
#[derive(Debug, PartialEq)]
pub enum Stop { Cancelled, Failed(Failure) }
#[derive(Clone, Debug, PartialEq)]
pub enum Failure { NoAnswer, Broken, Refused(u16), Overloaded(u16), Certificate, NoSpace { disk: Option<char>, missing: u64 }, NotWritten(PathBuf), WrongSum }
impl Failure { pub fn text(&self) -> String; }       // the table "Загрузка" of the design, word for word
impl Download {
    pub fn saved(&self) -> u64;                       // what lies in small.part
    pub fn remove(&self) -> std::io::Result<()>;      // the ready model, before it is downloaded anew
    pub async fn run(&self, cancel: watch::Receiver<bool>, report: impl Fn(Step)) -> Result<(), Stop>;
}
```

Сервер-подмена отдаёт два маленьких файла. Каждый запрос берёт следующий ход: `CutAfter(n)`, `SilentAfter(n)`, `NoRange`, `Status(code)`, `OtherBytes`, `Drop`. Ходы кончились - отдаёт, что просят. Он помнит заголовок `Range` каждого запроса. Папка моделей в тестах лежит внутри папки "Анна Тест …".

- [ ] **Шаг 1: Тесты.** Имя и что в нём утверждается:

| Тест | Утверждение |
| --- | --- |
| `the_whole_model_arrives_and_only_then_gets_its_name` | `Ok`; в `small` верные байты; `small.part` нет; пока идёт загрузка, `small` нет; последний `Loaded` равен `total()`, после него `Checking` |
| `a_broken_connection_goes_on_from_the_same_place` | `CutAfter(700)` → второй запрос с `bytes=700-`, между ними `Retrying`, итог `Ok` |
| `a_silent_connection_is_broken_off` | `SilentAfter(700)`, `silence` 50 мс → `bytes=700-`, `Ok` |
| `every_pass_asks_for_the_proxy_anew` | два обрыва → `client` вызван три раза |
| `a_site_that_cannot_go_on_starts_the_file_over` | `CutAfter(700)`, `NoRange` → байты верные, файл не длиннее нужного |
| `a_wrong_sum_removes_the_file` | `OtherBytes` → `Failed(WrongSum)`; этого файла в `small.part` нет, другой остался; `small` нет |
| `another_file_under_this_address_is_not_taken` | сайт объявил другую длину → `Failed(WrongSum)`, скачанная раньше часть цела |
| `the_next_address_goes_on_where_the_first_stopped` | первый адрес: `CutAfter(700)`, `Status(403)`; второй получает `bytes=700-`; `Ok` |
| `a_refusal_of_every_site_is_final` | `Status(403)` → `Failed(Refused(403))`, запрос один |
| `five_more_tries_without_a_byte_are_enough` | вечный `Drop` → `Failed(NoAnswer)`, запросов шесть |
| `a_new_part_starts_the_count_anew` | пять `Drop`, `CutAfter(700)`, четыре `Drop` → `Ok` |
| `cancelling_keeps_what_has_come` | отмена после 700 байт → `Cancelled` меньше чем за секунду, `saved()` их считает; новый запуск просит `bytes=700-` |
| `the_disk_is_asked_before_the_site` | свободно 1000 байт → `NoSpace { missing: остаток + 200 000 000 - 1000 }`, запросов нет |
| `a_disk_that_fills_up_meanwhile_is_told_as_such` | `ErrorKind::StorageFull` при записи → `NoSpace`, прочие ошибки записи → `NotWritten` |
| `files_that_are_all_here_are_only_checked` | полная `small.part` → `Ok` без запросов |
| `a_part_longer_than_its_file_is_dropped` | лишние байты в `small.part` → файл качается с начала, `Ok` |
| `a_torn_folder_under_the_name_of_the_model_is_replaced` | `small` без `model.bin` → `Ok`, внутри все файлы |
| `an_antivirus_that_holds_a_file_only_delays_the_name` (Windows) | файл в `small.part` открыт без права удаления 300 мс → `Ok` |
| `every_failure_is_told_as_in_the_design` | все восемь строк таблицы "Загрузка"; "освободи ещё 300 МБ" округляет вверх |
| `a_bad_certificate_is_recognised_inside_the_error` | `io::Error` с `rustls::Error::InvalidCertificate` внутри → `Certificate` |
| `the_journal_gets_the_site_without_the_address` | `site("https://cdn.example/x?key=secret")` → `cdn.example` |

- [ ] **Шаг 2: Запустить** → не собирается.
- [ ] **Шаг 3: Написать код.**
  - `small()`: адрес, закреплённая версия, четыре файла с размерами и суммами - из раздела 4 замысла.
  - Файлы по порядку списка. Файл нужной длины не запрашивается. Каждый заход начинается с адреса из `sources`, а не с адреса после перенаправления: в том ключ живёт недолго.
  - Отказы 401, 403, 404, 451 и плохой сертификат: следующий адрес, а если так ответили все - конец. 429, 5xx, молчание и обрыв: следующий адрес, потом пауза и новый проход. Показывается последняя причина прохода.
  - Сумма считается после загрузки в отдельном потоке.
  - Журнал, `Part::Whisper`: "загрузка начата", "загрузка прервалась", "загрузка окончена"; скачано, длительность, причина, сайт.
- [ ] **Шаг 4: Проверить** в Windows и Linux → всё проходит, весь модуль быстрее 10 с.

---

### Task 8: Загрузка внутри приложения

**Файлы:** `src-tauri/src/model_download.rs`, `src-tauri/src/lib.rs` (команды, `update_settings`, `shutdown`)

**Связи:**
- Берёт: `Card`, `StartGate`, `prepare_audio` (5), `Download` (7).
- Даёт команды окну: `install_recognition { fresh: boolean }`, `cancel_recognition_install`; из задачи 5 - `retry_recognition`, `use_built_in_python`; прежняя `open_journal_folder`.

```rust
/// One download at a time. Settings saved meanwhile wait for its end.
#[derive(Default)]
pub struct DownloadGate { /* … */ }
impl DownloadGate {
    pub fn begin(&self) -> Option<watch::Receiver<bool>>;   // None: one runs already
    pub fn cancel(&self);
    pub fn settings_changed(&self) -> bool;                  // true: a download runs, its end will start recognition
    pub fn end(&self) -> bool;                               // true: settings were saved meanwhile
}
pub fn card_of(step: &Step, total: u64) -> Card;
/// What the card shows after the download and whether recognition starts now. `before`: the card whose button was pressed.
pub fn after(result: &Result<(), Stop>, settings_changed: bool, saved: u64, total: u64, before: &Card) -> (Card, bool);
```

- [ ] **Шаг 1: Тесты.**

```rust
#[test]
fn a_second_press_changes_nothing() {
    let gate = DownloadGate::default();
    let cancel = gate.begin().unwrap();
    assert!(gate.begin().is_none() && !*cancel.borrow());
    gate.cancel();
    assert!(*cancel.borrow());
    assert!(!gate.end() && gate.begin().is_some());
}
#[test]
fn settings_saved_during_the_download_wait_for_its_end() {
    let gate = DownloadGate::default();
    assert!(!gate.settings_changed(), "без загрузки распознавание запускается сразу");
    let _cancel = gate.begin();
    assert!(gate.settings_changed() && gate.end());
}
#[test]
fn the_card_after_the_download() {
    // offer = Offer { unopened: Some("medium"), saved: 0, total: 10 }, broken = StartFailed { remedy: Some(DownloadAgain), .. }
    assert_eq!(after(&Ok(()), false, 10, 10, &offer), (Card::Starting, true));
    assert_eq!(after(&Err(Stop::Cancelled), false, 4, 10, &offer), (Card::Offer { unopened: Some("medium".into()), saved: 4, total: 10 }, false));
    assert_eq!(after(&Err(Stop::Cancelled), false, 4, 10, &broken), (Card::Offer { unopened: None, saved: 4, total: 10 }, false));
    assert_eq!(after(&Err(Stop::Failed(Failure::Broken)), false, 4, 10, &offer),
        (Card::DownloadFailed { reason: "Связь прервалась.".into(), saved: 4, total: 10 }, false));
    for stop in [Stop::Cancelled, Stop::Failed(Failure::Broken)] { assert_eq!(after(&Err(stop), true, 4, 10, &offer), (Card::Starting, true)); }
}
```

- [ ] **Шаг 2: Запустить** → не собирается.
- [ ] **Шаг 3: Написать код.**
  - `install_recognition` работает, только если карточка - `Offer`, `DownloadFailed` или, с `fresh`, `StartFailed` с `DownloadAgain`. В остальных случаях молча выходит. `fresh` сначала удаляет готовую модель.
  - После удачной загрузки карточка - `Starting`, и сразу `prepare_audio`. `saved` и `total` в `Facts` теперь берутся из `Download::saved()` и `Model::total()`.
  - `update_settings` не запускает распознавание, если `DownloadGate::settings_changed()` вернул `true`.
  - `shutdown` отменяет загрузку.
- [ ] **Шаг 4: Проверить** → Rust проходит. Дальше всю цепочку проверяет задача 11.

---

### Task 9: Карточка, строка под кнопкой, пояснения в настройках

**Файлы:**
- Создать: `src/recognition.ts`, `src/recognition-card.tsx`, `src/recognition.test.mjs`, `tools/browser-check/recognition.spec.mjs`
- Изменить: `src/types.ts`, `src/ui-state.ts`, `src/ui-state.test.mjs`, `src/app.tsx`, `src/settings-dialog.tsx`, `src/styles.css`, `src/testing/entry.tsx`

**Связи:**
- Берёт: `Card` (5), команды (5, 8).
- Даёт:

```ts
// types.ts; AppState.recognition: RecognitionCard | null, in emptyState null
export type RecognitionCard =
  | { stage: 'offer'; unopened: string | null; saved: number; total: number }
  | { stage: 'downloading'; saved: number; total: number; retrying: boolean }
  | { stage: 'checking' } | { stage: 'starting' }
  | { stage: 'downloadFailed'; reason: string; saved: number; total: number }
  | { stage: 'startFailed'; reason: string; remedy: 'builtInPython' | 'settings' | 'downloadAgain' | 'journal' | null };
// recognition.ts
export type CardAction = 'install' | 'cancel' | 'retry' | 'builtInPython' | 'settings' | 'downloadAgain' | 'journal';
export function cardView(card: RecognitionCard): { title: string; lines: string[]; progress: { done: number; total: number } | null; actions: { action: CardAction; label: string }[] };
/** The line under the listening button while recognition does not work. */
export function recognitionLine(card: RecognitionCard): string;
```

- [ ] **Шаг 1: Тесты Node.** Заголовки и надписи - из таблицы раздела 5 замысла.

```js
const offer = (saved, unopened = null) => cardView({ stage: 'offer', unopened, saved, total: 486212372 });
test('the button names the size, the rest or neither', () => {
  assert.equal(offer(0).actions[0].label, 'Установить расшифровку · 486 МБ');
  assert.equal(offer(2370).actions[0].label, 'Установить расшифровку · 486 МБ');          // less than a megabyte
  assert.equal(offer(212000000).actions[0].label, 'Продолжить загрузку · 274 МБ');
  assert.ok(offer(212000000).lines.includes('Скачано 212 из 486 МБ.'));
  assert.equal(offer(486212372).actions[0].label, 'Установить расшифровку');               // all is here, only not checked
  assert.ok(offer(0, 'large-v3-turbo').lines.includes('Модель large-v3-turbo на этом компьютере не открылась.'));
});
test('the line under the button says the same in short', () => {
  const line = card => recognitionLine(card);
  assert.equal(line({ stage: 'offer', unopened: null, saved: 0, total: 1 }), 'Расшифровка не установлена');
  assert.equal(line({ stage: 'downloading', saved: 212000000, total: 486212372, retrying: false }), 'Скачиваю модель: 44 %');
  assert.equal(line({ stage: 'checking' }), 'Проверяю скачанное…');
  assert.equal(line({ stage: 'starting' }), 'Включаю распознавание…');
  assert.equal(line({ stage: 'downloadFailed', reason: 'x', saved: 0, total: 1 }), 'Расшифровка не установлена');
  assert.equal(line({ stage: 'startFailed', reason: 'x', remedy: null }), 'Не удалось включить распознавание');
});
```

  Ещё: у каждой `remedy` своя надпись; `downloadFailed` показывает причину и "Скачано 212 из 486 МБ, эта часть сохранена.", а без скачанного - только причину; при `retrying` есть "Связь прервалась, пробую снова…". В `ui-state.test.mjs` `soundStatus` берёт строку из карточки, если она есть, иначе "Подготовка звука…".
- [ ] **Шаг 2: Тесты в браузере.** В `testing/entry.tsx` - `recognition(card)`: ставит карточку, а `audioReady` становится `card === null`. Новые команды в подмене: загрузка → `downloading`, отмена → `offer`, повтор → `starting`.

| Тест | Утверждение |
| --- | --- |
| `a new person sees one button with the size of the download` | область "Распознавание речи" видна без комнаты и при "Никто, только расшифровка"; одна кнопка; красной полосы нет; к сервисам моделей не обращались |
| `the download shows how far it is and can be cancelled` | полоса с `aria-valuenow` 212 и `aria-valuemax` 486, "212 из 486 МБ", "Отменить" вызывает `cancel_recognition_install` |
| `a failed download tells why and goes on` | причина целиком, "Повторить" → `install_recognition { fresh: false }` |
| `every remedy has its button` | четыре `remedy` → `use_built_in_python`; окно настроек; `install_recognition { fresh: true }`; `open_journal_folder` |
| `a second press right after the first does not cancel` | двойной щелчок и два быстрых Enter → одна `install_recognition`, ни одной отмены; через 0,5 с "Отменить" работает |
| `the keyboard stays on the card` | после Enter фокус внутри карточки в каждом состоянии |
| `only a change of state is announced` | область `role="status"` не меняет текст, пока растут мегабайты |
| `listening waits for recognition` | "Начать расшифровку" выключена, подсказка - "Расшифровка пока не работает. Что сделать, написано вверху окна." |
| `the smallest window holds the card and the room` | 900×650, самая длинная причина: без прокрутки вбок, кнопки видны, история комнаты видна |
| `the settings explain auto` | два пояснения из раздела 5 замысла в Windows, в Linux их нет |

- [ ] **Шаг 3: Запустить** → падают.
- [ ] **Шаг 4: Написать код.** Карточка - сразу после `ErrorBanner` в `main`, вид - как у `.room-recovery-panel`. Главная кнопка - один и тот же элемент во всех состояниях; 400 мс после смены состояния она не отвечает на нажатие. Когда кнопки пропадают, фокус переходит на саму карточку. "Открыть настройки" открывает окно с раскрытым разделом "Распознавание речи".
- [ ] **Шаг 5: Проверить.** Node, типы, браузер → всё проходит. Снимки всех состояний карточки посмотреть глазами.

---

### Task 10: Обновление, удаление, README

**Файлы:**
- Создать: `src-tauri/windows/installer-hooks.nsh`
- Изменить: `src-tauri/tauri.installer.conf.json` (`nsis.installerHooks`), `README.md`, `README-build.md`

**Связи:** берёт `whisper\set.json` (3) и `vm.py` (1).

- [ ] **Шаг 1: Правила установщика.** `NSIS_HOOK_PREINSTALL` и `NSIS_HOOK_PREUNINSTALL` делают одно и то же, до копирования и удаления файлов:
  1. Закрывают приложение тем же вопросом, что и сейчас (`CheckIfAppIsRunning`). Отказ человека ничего не меняет.
  2. Ждут до 10 с, пока `whisper\python.exe` освободится. Потом закрывают процесс, который держит именно этот файл. Другие `python.exe` не трогают.
  3. Удаляют `$INSTDIR\whisper` целиком, только если в ней есть `set.json`.
  При установке, если `$INSTDIR\whisper` есть, не пуста и без `set.json`, это чужая папка. Установщик говорит: "В этой папке уже есть чужая папка whisper. Выбери для While We Talk другую папку." - и останавливается.
- [ ] **Шаг 2: Проверить в машине.** Для обновления собрать установщик с временным номером 0.10.1 через второй `--config`, в репозиторий номер не попадает.

| Проверка | Что должно получиться |
| --- | --- |
| 0.10.0 → 0.10.1, "поверх" и "сначала удалить" | файлы только новые: лишний файл, положенный в `whisper`, исчез; модель, комнаты и настройки на месте |
| то же, пока идёт расшифровка | процесс закрыт, ошибок "файл занят" нет; посторонний `python.exe` жив |
| 0.10.1 → 0.10.0 | приложение открывается, настройки прежние |
| удаление без галочки | папки приложения нет, модель осталась |
| удаление с галочкой | нет и `%LOCALAPPDATA%\local.sobesednik.desktop` |
| чужая папка `whisper` в выбранной папке | отказ, чужие файлы целы |

- [ ] **Шаг 3: README.** По разделу 10 замысла. Команда для модели точнее:

```powershell
& "$env:LOCALAPPDATA\While We Talk\whisper\python.exe" -c "from faster_whisper.utils import download_model; download_model('large-v3-turbo')"
```

  Каждую команду из README выполнить в машине или, если это скачало бы больше разрешённого, проверить до начала загрузки.

---

### Task 11: Проверка в Linux и на чистой Windows

**Файлы:** правок нет, кроме исправлений найденного. Каждое исправление начинается с теста.

- [ ] **Шаг 1: Все тесты.** Windows: Rust, Python, Node, типы, браузер. Linux: Rust, Python, сборка `.deb`, `scripts/test-linux-audio.sh`.
- [ ] **Шаг 2: Обычный человек.** Чистая машина, собранный установщик, Python и библиотек Microsoft нет. Карточка с "486 МБ" → загрузка → "Начать расшифровку" → проигранная запись появляется в комнате текстом. Ни один сервис моделей не подключён. Снимок экрана на каждом шаге.
- [ ] **Шаг 3: Плохая сеть.** По дороге связь выключается на 20 с и возвращается; приложение закрывается и открывается; загрузка продолжается, а не начинается заново. Потом связи нет совсем: причина и "Повторить".
- [ ] **Шаг 4: Прокси и сертификаты.** Прямой выход закрыт, открыт только через системный прокси → модель качается. Дата в машине переведена на 2040 год → текст о сертификате.
- [ ] **Шаг 5: Поломки.** Удалён `ctranslate2.dll` → "Файлы распознавания удалены или повреждены…". Испорчен `model.bin` → "Скачать модель заново" работает. В настройках чужой Python без пакетов → "Включить встроенный Python" работает. В журнале есть исходный текст, но нет имени пользователя и ключей доступа.
- [ ] **Шаг 6: Скорость** на четырёх ядрах: фраза 4,6 с, время расшифровки. Первый запуск после установки: время до готовности.
- [ ] **Шаг 7: Защитник Windows** в машине включён и ничего не отправил в карантин.
- [ ] **Шаг 8: Независимая проверка** всех правок свежим взглядом: `git diff` вместе с новыми файлами, замысел, раздел "На что смотреть при проверке". Найденное исправить и прогнать тесты ещё раз.
- [ ] **Шаг 9: Итог пользователю:** что проверено, что нет, где установщик. Текст коммита и команды - для него. Выпуск, ответ в issue и копия модели на GitHub - только по его просьбе.
