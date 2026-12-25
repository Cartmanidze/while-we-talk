"""Local inference. Rust owns devices, phrase boundaries, context and providers."""
import argparse
import copy
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import re
import sys
import threading
import time

# "auto" loads the first of these that is already on this computer.
AUTO_MODELS = {
    # Best for live speech first: turbo is nearly as accurate as large-v3 and several times faster.
    'cuda': ('large-v3-turbo', 'large-v3', 'medium', 'small'),
    # Without a graphics card the larger models transcribe slower than people speak.
    'cpu': ('small', 'medium', 'large-v3-turbo', 'large-v3'),
}
TURBO = 'large-v3-turbo'
FAST_TURBO = 'large-v3-turbo-fast'
# The only library of NVIDIA that CTranslate2 for Windows needs. It opens a second one beside it by itself.
NVIDIA_LIBRARY = 'cublas64_12.dll'
# Shorter windows made Turbo repeat sentences. Keep at least 14 seconds in
# total and at least 11 seconds of padding when the normal window allows it.
TURBO_MIN_SECONDS = 14
TURBO_PAD_SECONDS = 11
# In long speech of ordinary loudness fast Turbo weighs 8 versions of the text, elsewhere 5. Weighing 8 everywhere
# saved 4 errors of 297 and took 8 % longer (21 December 2026, 240 recordings).
WIDE_SEARCH_SECONDS = 5
WIDE_SEARCH_RMS = 0.003

# Stock phrases Whisper produces for noise, breath and music: they come from the subtitles
# it was trained on. A phrase is dropped only when it is the whole text or ends it, never
# in the middle of speech.
INVENTED = [re.compile(pattern) for pattern in (
    r'продолжение следует',
    r'(пожалуйста )?(подписывайтесь|подпишитесь) на (наш |мой )?канал'
    r'( и (подписывайтесь на (наш |мой )?канал|ставьте лайк\w*))*',
    r'(ставьте|поставьте) лайк\w*( и подписывайтесь на (наш |мой )?канал)?',
    # Subtitle credits. The invented author is a nickname; a sentence about a real person stays.
    r'субтитры (сделал|делал|создал|создавал|подготовил|подогнал|добавил)[аи]? (\w*[a-z]\w*|симон)',
    r'редактор субтитров( \w+){1,3}( корректор( \w+){1,3})?',
    r'спасибо за просмотр',
    r'thanks? (you )?for watching',
)]

# Whole texts Whisper writes over melodies, chimes and breath when nobody speaks: each of them came out of a run
# on noise alone (22 December 2026), the forms next to them are the same phrases as a model varies them.
# Unlike INVENTED, people do say these: one is dropped only when it is the whole text and the sound is unlike
# speech in Russian or English. Matched against plain_words of the text.
STOCK = re.compile(
    r'thank you( very much| so much)?|thanks|you|bye( bye)?|goodbye'
    r'|((we|i) ?ll |(we|i) will )?(be right back|see you next time)'
    r'|all right|alright|amen|uh|oh|okay|ok|what ?s( up)?|hello everyone'
    r'|(\w+ )?музыка|м( м)+|[уао]х')
# How likely the sound must be Russian or English for such a text to stay. Over noise a model spreads the
# likelihood across many languages; over speech, even faint or in noise, it gathers on one or two.
STOCK_LANGUAGE_CHANCE = 0.7

# Keep initials in subtitle credits with their surnames.
SENTENCE_BREAK = re.compile(r'(?<=[.!?…])(?<!\b[A-ZА-ЯЁ]\.)\s+')

# Speech languages a room can choose. In "ru+en" each phrase is decoded in the more likely of the two.
LANGUAGES = ('ru', 'en', 'ru+en')

# RMS of the whole phrase including the pause. Rust lets in syllables from 0.0003, and the
# pauses between them bring the mean of such a phrase lower. Quieter than this even a train
# of faint clicks can be mistaken for speech after gain.
MIN_PHRASE_RMS = 0.00018
# What is left after echo removal is more likely a residue of the echo than a quiet voice.
ECHO_RESIDUE_RMS = 0.0003
QUIET_RMS = 0.01
TARGET_RMS = 0.025
MAX_GAIN = 50.0

# A word or a group of up to four words said this many times in a row is a decoding loop, not speech.
# On the English lesson of 5 December people repeated a word up to five times ("Да, да, да, да, да",
# a drill), while the loops ran 14 to 112 times: up to seven repeats stay.
STUCK_REPEATS = 8
KEPT_REPEATS = 3
LONGEST_REPEATED_GROUP = 4

# A decoding loop writes until the model stops it at 224 tokens, half of its window, and the spare passes repeat
# that. One pass may write this many pieces of text (tokens) instead: a few to start with and some for each second
# of sound. Speech three times faster than usual filled 36 % of this in short phrases and 75 % in ten seconds
# without a pause (16 December 2026).
TOKENS_BASE = 32
TOKENS_PER_SECOND = 15

# Asked for the text alone, without timestamp tokens, a model sometimes ends a long phrase at a comma inside
# a sentence: two of 560 recordings with `small` on 22 December 2026. With timestamps both came out whole.
# A text that stops at a comma with fewer words than this for each second of its sound is decoded again.
CUT_SHORT_WORDS_PER_SECOND = 1.4


def allowed_tokens(samples):
    """How many tokens one pass may write for a phrase of `samples`."""
    return TOKENS_BASE + int(TOKENS_PER_SECOND * samples / 16000)


def cut_short(text, samples):
    """A text that stops at a comma and is short for `samples` of sound."""
    return text.endswith(',') and len(text.split()) < CUT_SHORT_WORDS_PER_SECOND * samples / 16000


def read_audio(stream, count, limit=320000):
    if type(count) is not int or not 0 <= count <= limit:
        raise ValueError('invalid_sample_count')
    remaining = count * 4
    chunks = []
    while remaining:
        chunk = stream.read(remaining)
        if not chunk:
            raise ValueError('truncated_audio')
        chunks.append(chunk)
        remaining -= len(chunk)
    data = b''.join(chunks)
    # Imported here: the worker reports that it is ready before anything heavy loads.
    import numpy as np
    if not np.isfinite(np.frombuffer(data, dtype='<f4')).all():
        raise ValueError('nonfinite_audio')
    return data


def remove_echo(mic, playback):
    """Subtract only an acoustically matched copy of the output, including early reflections.
    The reference covers the mic phrase plus a short range of possible device delays."""
    import numpy as np
    n = len(mic)
    if n < 6400 or len(playback) < n or not np.any(playback):
        return mic
    # Only complete overlaps are considered. No circular wrap at the end of the FFT.
    size = 1 << (len(playback) - 1).bit_length()
    spectrum = np.fft.rfft(playback, size)
    remaining = mic
    taps = set()
    for reflection in range(4):
        corr = np.fft.irfft(spectrum * np.fft.rfft(remaining, size).conj(), size)[:len(playback) - n + 1]
        lag = int(np.argmax(np.abs(corr)))
        strength = np.linalg.norm(playback[lag:lag + n]) * np.linalg.norm(remaining)
        if not strength or abs(corr[lag]) < (0.32 if reflection == 0 else 0.12) * strength:
            break
        # A small band of neighbouring lags accounts for filtering and fractional delays.
        if lag in taps:
            break
        taps.update(range(max(0, lag - 3), min(len(corr), lag + 4)))
        bank = np.stack([playback[i:i + n] for i in sorted(taps)])
        gram = bank @ bank.T
        gram.flat[::len(bank) + 1] += max(float(gram.trace()) / len(bank) * 1e-5, 1e-10)
        weights = np.linalg.solve(gram, bank @ mic)
        remaining = mic - weights @ bank
        if np.max(np.abs(remaining)) < ECHO_RESIDUE_RMS:
            break
    # If independent speech dominates, keep it bit for bit.
    if not taps or not np.isfinite(remaining).all() or np.linalg.norm(remaining) > .72 * np.linalg.norm(mic):
        return mic
    return remaining


def plain_words(text):
    return ' '.join(re.sub(r'[^\w\s]', ' ', text.lower().replace('ё', 'е')).split())


def is_invented(text):
    plain = plain_words(text)
    if any(pattern.fullmatch(plain) for pattern in INVENTED):
        return True
    # One sound stretched over the whole phrase, such as "А-а-а-а-а!".
    letters = re.sub(r'[\W\d_]', '', plain)
    return len(letters) >= 4 and len(set(letters)) == 1


def is_stock(text):
    return bool(STOCK.fullmatch(plain_words(text)))


def speech_chance(chances):
    """How likely the sound is Russian or English speech. `chances`: {code: probability}.
    The two count together in every room: the app is used with both, and an accent moves the likelihood from one
    to the other. A real "Thank you" with a Russian accent must stay in an English room."""
    return chances.get('ru', 0.0) + chances.get('en', 0.0)


def clean_text(parts):
    # Without timestamp tokens several sentences can arrive as one segment.
    kept = [sentence for part in parts for sentence in SENTENCE_BREAK.split(part.strip()) if sentence]
    # Invented phrases come at the end of what the model returns. A credit may span two parts:
    # "Редактор субтитров …" followed by "Корректор …".
    while kept:
        if is_invented(kept[-1]):
            del kept[-1:]
        elif len(kept) > 1 and is_invented(f'{kept[-2]} {kept[-1]}'):
            del kept[-2:]
        else:
            break
    text = trim_repeats(' '.join(kept))
    # On noise a model can return punctuation alone.
    return text if re.search(r'[^\W_]', text) else ''


def trim_repeats(text):
    """Cuts a decoding loop ("сестра, сестра, …" fifty times) to three repeats and an ellipsis, and a letter
    stretched over a word ("Вауууууу") to three letters. Ordinary repeats such as "Да, да, да" stay."""
    words = text.split()
    keys = [plain_words(word) for word in words]
    kept = []
    i = 0
    while i < len(words):
        for size in range(1, LONGEST_REPEATED_GROUP + 1):
            group = keys[i:i + size]
            repeats = 1
            while keys[i + repeats * size:i + (repeats + 1) * size] == group:
                repeats += 1
            if repeats >= STUCK_REPEATS:
                kept.extend(words[i:i + KEPT_REPEATS * size])
                kept[-1] = kept[-1].rstrip(',.;:!?…') + '…'
                i += repeats * size
                break
        else:
            kept.append(words[i])
            i += 1
    return re.sub(r'([^\W\d_])\1{5,}', r'\1\1\1', ' '.join(kept))


def repeated_words(text):
    """A reason to check the audio again, never a reason to delete words."""
    words = plain_words(text).split()
    if len(words) == 2:
        return words[0] == words[1]
    for i, word in enumerate(words):
        if words[i:i + 3] == [word] * 3:
            return True
        for size in range(2, (len(words) - i) // 2 + 1):
            if words[i + size] == word and words[i:i + size] == words[i + size:i + 2 * size]:
                return True
    return False


def repeated_audio(audio):
    """Two similar bursts separated by a pause may be a deliberately repeated question.
    Compare their 10 ms loudness contours before a short window can lose the second one."""
    import numpy as np
    blocks = audio[:len(audio) // 160 * 160].reshape(-1, 160)
    levels = np.sqrt(np.mean(blocks ** 2, axis=1))
    active = np.flatnonzero(levels > 0.035 * levels.max())
    if len(active) < 2:
        return False
    split = np.argmax(np.diff(active))
    left, right = active[split:split + 2]
    if right - left < 10:
        return False
    first, second = levels[active[0]:left + 1], levels[right:active[-1] + 1]
    if min(len(first), len(second)) < max(25, 0.8 * max(len(first), len(second))):
        return False
    first, second = first - first.mean(), second - second.mean()
    scale = np.linalg.norm(first) * np.linalg.norm(second)
    return scale > 0 and np.correlate(first, second, 'full').max() > 0.8 * scale


def pick_language(probabilities):
    """'en' only when English is more likely than Russian. Pairs (code, probability) as detect_language gives them."""
    chances = dict(probabilities)
    return 'en' if chances.get('en', 0.0) > chances.get('ru', 0.0) else 'ru'


def pair_language_model(base):
    """faster-whisper's WhisperModel that, asked for the language of a phrase, chooses only between Russian
    and English, and encodes the sound once: the decoder gets the window the language check already encoded.
    On the processor the encoder is most of the time a phrase takes, so a second pass would double it."""
    import numpy as np
    from faster_whisper.audio import pad_or_trim

    class PairLanguageModel(base):
        # The window the decoder reads first, and what the encoder made of it.
        _first_window = None
        short_window = False

        def encode_window(self, features):
            # faster-whisper pads the mel spectrogram with zeros to 30 seconds.
            # Inspect all frequency bins and remove only the end of that padding.
            if self.short_window and features.ndim == 2 and features.shape[-1] == 3000:
                used = np.flatnonzero(np.any(features, axis=0))
                if len(used):
                    seconds = int(used[-1]) // 100 + 1
                    frames = 100 * max(TURBO_MIN_SECONDS, seconds + TURBO_PAD_SECONDS)
                    features = np.ascontiguousarray(features[:, :frames])
            return super().encode(features)

        def detect_language(self, audio=None, features=None, vad_filter=False, vad_parameters=None,
                            language_detection_segments=1, language_detection_threshold=0.5):
            if features is not None and features.shape[-1] <= 1:
                # VAD found no speech. The decoder skips this empty window too.
                self._first_window = None
                return 'ru', 0.0, []
            if features is None:
                _, _, chances = super().detect_language(audio, features, vad_filter, vad_parameters,
                                                        language_detection_segments, language_detection_threshold)
            else:
                # Cut as faster-whisper's decoder cuts it: the frames without the last one, padded to 30 seconds.
                window = pad_or_trim(features[..., :max(features.shape[-1] - 1, 0)])
                encoded = self.encode_window(window)
                self._first_window = (window, encoded)
                chances = [(token[2:-2], chance) for token, chance in self.model.detect_language(encoded)[0]]
            language = pick_language(chances)
            return language, dict(chances).get(language, 0.0), chances

        def encode(self, features):
            # The same frames give the same encoding: any other sound is encoded anew.
            remembered = self._first_window
            self._first_window = None
            if remembered is not None and np.array_equal(remembered[0], features):
                return remembered[1]
            return self.encode_window(features)

    return PairLanguageModel


def candidate_models(choice, device, downloaded=False):
    """`downloaded`: the app itself put the libraries of NVIDIA there. They came for Turbo. When it does not run, the
    app starts again on the processor instead of trying the next model on the card."""
    choice = (choice or 'auto').strip()
    if choice.lower() != 'auto':
        return [choice]
    if downloaded:
        return [FAST_TURBO]
    names = list(AUTO_MODELS[device])
    # A portable trial can carry its own Turbo weights without changing the user's cache.
    if device == 'cuda' and (Path(__file__).with_name(TURBO) / 'model.bin').is_file():
        names.insert(0, FAST_TURBO)
    return names


class StartError(RuntimeError):
    """Why recognition cannot start. The text is for the journal. `facts` go to the app beside it: one word for the
    cause (`code`) and what it is about, a model or a package."""

    def __init__(self, text, code, **about):
        super().__init__(text)
        self.facts = dict(code=code, **about)


def memory_ran_out(error):
    """Windows tells about it in the language of the computer; the number, where there is one, is the same everywhere."""
    return isinstance(error, MemoryError) or getattr(error, 'winerror', None) in (8, 14, 1455) or bool(re.search(
        r'out of memory|failed to allocate|bad.alloc|paging file is too small|файл подкачки слишком мал', str(error), re.I))


def model_failure(error, own):
    """One word for a model that did not load. `own`: it lies in the folder of the app, so it was downloaded."""
    if memory_ran_out(error):
        return 'no_memory'
    # The graphics card or its libraries: another copy of the model would not help.
    if re.search(r'CUDA (failed|support)|cudaError|cublas|cudnn|compute type', str(error), re.I):
        return 'other'
    # A folder that is not there reaches the library as a name it does not know or cannot parse.
    unknown = (isinstance(error, FileNotFoundError) or type(error).__name__ == 'HFValidationError'
               or isinstance(error, ValueError) and 'Invalid model size' in str(error))
    return 'no_model' if unknown and not own else 'model_broken'


class WrongText(RuntimeError):
    """The card computes, but does not read what is said in the recording."""


def card_failure(error, own):
    """As model_failure, for a card whose libraries the app downloaded: it has words of its own for more troubles."""
    if isinstance(error, WrongText):
        return 'wrong_text'
    if re.search(r'CUDA failed with error out of memory|CUBLAS_STATUS_ALLOC_FAILED', str(error)):
        return 'card_memory'
    if re.search(r'no CUDA-capable device|driver version is insufficient', str(error)):
        return 'no_card'
    return model_failure(error, own)


def phrase_facts(ways, error):
    """What the app gets beside the text of an error in a phrase. On the libraries it downloaded it leaves the card
    after that and tells a person why."""
    if not ways:
        return {}
    code = card_failure(error, True)
    return {'code': code if code in ('no_card', 'card_memory', 'no_memory') else 'other'}


def pick_way(ways, load, own):
    """Returns (way, model) for the first way of computing in which the card reads the recording. The next one is tried
    only after a wrong text or a way the card does not know: it takes more memory of the card."""
    failures = []
    for way in ways:
        try:
            return way, load(way)
        except Exception as error:
            # The text only. The error itself would keep the model on the card beside the next one.
            failures.append(f'{way}: {type(error).__name__}: {str(error)[:150]}')
            if way == ways[-1] or not (isinstance(error, WrongText) or 'compute type' in str(error)):
                raise StartError(' | '.join(failures), card_failure(error, own)) from error


def pick_model(candidates, load, own=()):
    """Returns (name, model) for the first candidate that `load` can open. `own`: the names of those that lie in the
    folder of the app. When none opens, the error names the model to speak about: one the app downloaded, else
    one that is on this computer, else the first."""
    failures = []
    for name in candidates:
        try:
            return name, load(name)
        except Exception as error:
            code = error.facts['code'] if isinstance(error, StartError) else model_failure(error, name in own)
            failures.append((name, code, f'{name}: {type(error).__name__}: {str(error)[:400]}'))
    name, code, _ = min(failures, key=lambda failure: (failure[0] not in own, failure[1] == 'no_model'))
    raise StartError(' | '.join(text for _, _, text in failures), code, model=name, own=name in own)


def load_packages():
    """Everything recognition is made of except the model itself: a broken installation must show before a person
    downloads a model for it. Without this the library behind the silence check waited for the first phrase."""
    try:
        import numpy
        import faster_whisper
        import onnxruntime
        from faster_whisper.vad import get_vad_model
        get_vad_model()
    except ModuleNotFoundError as error:
        raise StartError(str(error), 'no_package', package=(error.name or '').split('.')[0]) from error
    except Exception as error:
        code = 'no_memory' if memory_ran_out(error) else 'no_library'
        raise StartError(f'{type(error).__name__}: {error}', code) from error


def open_nvidia_library(folder, downloaded):
    """Opens the library of NVIDIA before the model needs it. Missing or cut short, it leaves a process with two lanes
    waiting forever (24 December 2026); opened alone, it fails at once. `downloaded`: the app put it into `folder`.
    One's own folder may hold another version, for another version of CTranslate2: that one is not looked at."""
    if not downloaded and not (Path(folder or '') / 'nvidia' / 'cublas' / 'bin' / NVIDIA_LIBRARY).is_file():
        return
    import ctypes
    try:
        # Without a window of Windows about a bad file: nobody would see it, and the process would wait for an answer.
        ctypes.windll.kernel32.SetErrorMode(0x8001)
        # Looked for as CTranslate2 does it, by its name.
        ctypes.WinDLL(NVIDIA_LIBRARY, winmode=0)
    except OSError as error:
        code = 'no_memory' if memory_ran_out(error) else 'library_broken' if downloaded else 'other'
        raise StartError(f'{type(error).__name__}: {error}', code) from error


def probe_phrase():
    """A recording whose words are known. Its text, its author and its licence are in probe_phrase.txt."""
    import wave
    import numpy as np
    with wave.open(str(Path(__file__).with_name('probe_phrase.wav')), 'rb') as sound:
        return np.frombuffer(sound.readframes(sound.getnframes()), dtype='<i2').astype('<f4') / 32768


def reads_right(text):
    """Whether at least half of the words of the recording are in `text`. A card that computes wrong writes
    exclamation marks or something nobody said."""
    said = Path(__file__).with_name('probe_phrase.txt').read_text(encoding='utf-8').splitlines()[0]
    words, heard = plain_words(said).split(), plain_words(text).split()
    return 2 * sum(word in heard for word in words) >= len(words)


def thread_count(cores):
    """How many threads the processor gets: more of them than cores only get in each other's way. On four cores of
    a laptop a phrase of 4.6 s took 5.8 s with eight threads and 4.0 s with four (23 December 2026)."""
    return min(8, cores or 8)


def own_folder(name, models_dir):
    """The folder of a model the app downloaded itself, or None."""
    if not models_dir or re.search(r'[\\/:]', name):
        return None
    folder = Path(models_dir) / (TURBO if name == FAST_TURBO else name)
    return folder if (folder / 'model.bin').is_file() else None


def model_location(name, models_dir=None):
    """A model name, a folder, or "owner/repository::folder" for a model kept in a subfolder of a downloaded repository.
    A model in the folder of the app goes before one of the same name anywhere else."""
    own = own_folder(name, models_dir)
    if own:
        return str(own)
    if name in (TURBO, FAST_TURBO):
        portable = Path(__file__).with_name(TURBO)
        return str(portable) if (portable / 'model.bin').is_file() else TURBO
    if '::' in name:
        from huggingface_hub import snapshot_download
        repository, folder = name.split('::', 1)
        return str(Path(snapshot_download(repository, local_files_only=True)) / folder)
    return name


class WhisperInference:
    def __init__(self, cuda_lib_dir, choice='auto', models_dir=None, ways=()):
        """`ways`: the app downloaded the libraries in `cuda_lib_dir` itself, and these are the ways of computing to try
        on the card, in this order. Empty: one's own folder of NVIDIA, or the processor."""
        self.model = None
        self.model_name = None
        self.choice = choice
        self.models_dir = models_dir
        self.cuda_lib_dir = cuda_lib_dir
        self.ways = ways
        # The way that worked.
        self.way = None
        self.dll_handles = []
        # The app passes the folder only when it holds the NVIDIA libraries.
        self.device = 'cuda' if sys.platform == 'win32' and cuda_lib_dir else 'cpu'
        for name in ('cublas', 'cudnn'):
            if self.device != 'cuda' or not cuda_lib_dir:
                break
            directory = Path(cuda_lib_dir) / 'nvidia' / name / 'bin'
            if directory.is_dir():
                os.environ['PATH'] = str(directory) + os.pathsep + os.environ.get('PATH', '')
                self.dll_handles.append(os.add_dll_directory(str(directory)))
        os.environ['HF_HUB_OFFLINE'] = '1'
        os.environ['HF_HUB_DISABLE_TELEMETRY'] = '1'

    def second_channel(self):
        # CTranslate2 owns the parallel workers and shares the weights. Keep mutable
        # faster-whisper state (in particular language detection) private to each call lane.
        other = copy.copy(self)
        other.model = copy.copy(self.model)
        if hasattr(self.model, 'feature_extractor'):
            other.model.feature_extractor = copy.copy(self.model.feature_extractor)
        other.model._first_window = None
        return other

    def warmed(self, load_seconds, warmup_seconds):
        way = {'way': self.way} if self.ways else {}
        return {'type': 'warmup', 'load_seconds': load_seconds, 'warmup_seconds': warmup_seconds,
                'model': self.model_name, **way}

    def warmup(self, parallel=False):
        if self.model is not None:
            return self.warmed(0.0, 0.0)
        started = time.perf_counter()
        load_packages()
        if self.device == 'cuda':
            open_nvidia_library(self.cuda_lib_dir, bool(self.ways))
        import numpy as np
        from faster_whisper import WhisperModel
        loaded = started
        PairLanguageModel = pair_language_model(WhisperModel)
        # Silence does not show that a card computes wrong.
        sound = probe_phrase() if self.ways else np.zeros(16000, dtype=np.float32)

        def load_one(name, workers, compute):
            nonlocal loaded
            model = PairLanguageModel(model_location(name, self.models_dir), device=self.device, compute_type=compute,
                                      cpu_threads=thread_count(os.cpu_count()), num_workers=workers, local_files_only=True)
            loaded = time.perf_counter()
            # The first pass is part of loading: a model that does not fit in memory fails here,
            # and the next candidate gets its chance.
            segments, _ = model.transcribe(sound, language='ru', beam_size=1,
                                           vad_filter=False, condition_on_previous_text=False)
            text = ' '.join(segment.text for segment in segments)
            if self.ways and not reads_right(text):
                raise WrongText(text.strip())
            return model

        def load_lanes(name, compute):
            if parallel and self.device == 'cuda':
                try:
                    return load_one(name, 2, compute)
                except WrongText:
                    # One worker would read it as wrong.
                    raise
                except Exception:
                    # Preserve the selected model even when two workers do not fit.
                    pass
            return load_one(name, 1, compute)

        def load(name):
            if self.ways:
                self.way, model = pick_way(self.ways, lambda way: load_lanes(name, way), name in own)
                return model
            compute = 'float16' if self.device == 'cuda' else 'int8'
            if self.device == 'cuda' and name == FAST_TURBO:
                compute = 'int8_float16'
            return load_lanes(name, compute)

        candidates = candidate_models(self.choice, self.device, bool(self.ways))
        own = [name for name in candidates if own_folder(name, self.models_dir)]
        self.model_name, self.model = pick_model(candidates, load, own)
        return self.warmed(loaded - started, time.perf_counter() - loaded)

    @property
    def without_timestamps(self):
        # Rust already timestamps the whole phrase.
        return self.device == 'cuda' and self.model_name in ('small', FAST_TURBO)

    def prompt_tokens(self, hint, without_timestamps=None):
        """How many tokens a request to the model starts with. faster-whisper builds that start itself, so the
        count stays right when the library changes it. The language does not change the length."""
        from faster_whisper.tokenizer import Tokenizer
        tokenizer = Tokenizer(self.model.hf_tokenizer, self.model.model.is_multilingual, task='transcribe', language='en')
        if without_timestamps is None:
            without_timestamps = self.without_timestamps
        return len(self.model.get_prompt(tokenizer, [], without_timestamps=without_timestamps,
                                         hotwords=hint.strip() or None))

    def token_limit(self, samples, hint, without_timestamps=None):
        """What to ask faster-whisper for (`max_new_tokens`), so that one pass may write `allowed_tokens`.
        CTranslate2 ends a pass at half of the start of the request and the tokens asked for, counted together,
        and one token past what was asked: asked for X after a start of P tokens, a pass writes
        min(X + 1, (P + X) // 2). Measured with CTranslate2 4.7.1 on 16 December 2026, 44 pairs of P and X.
        So after a short start twice the tokens are asked for, less the start. Never less than the tokens
        themselves: a library that counts differently must not cut speech. Never more than the model's window
        has left after the start: asked for more, faster-whisper raises an error."""
        allowed, start = allowed_tokens(samples), self.prompt_tokens(hint, without_timestamps)
        return min(max(allowed, 2 * allowed - start), self.model.max_length - start)

    def skips_timestamps(self, short_window):
        """Whether a pass over such a window is asked for the text alone."""
        return short_window if self.model_name == FAST_TURBO else self.without_timestamps

    def decode(self, audio, hint, language, short_window, wide_search=False, timestamps=False):
        # A retry must not reuse the short encoding, even for an identical ru+en window.
        self.model._first_window = None
        self.model.short_window = short_window
        no_times = not timestamps and self.skips_timestamps(short_window)
        options = dict(beam_size=5 if self.device == 'cuda' else 1, vad_filter=True, condition_on_previous_text=False,
                       without_timestamps=no_times, temperature=(0.0, 0.2, 0.4), hotwords=hint.strip() or None,
                       max_new_tokens=self.token_limit(len(audio), hint, no_times))
        if short_window:
            options.update(beam_size=8 if wide_search else 5, repetition_penalty=1.05)
        # How likely each language is for this sound: known only where the pass itself chose the language.
        chances = None
        if language == 'ru+en':
            segments, info = self.model.transcribe(audio, language=None, **options)
            language = info.language
            if info.all_language_probs is not None:
                chances = dict(info.all_language_probs)
            if language not in ('ru', 'en'):
                language = pick_language(info.all_language_probs or ())
                segments, _ = self.model.transcribe(audio, language=language, **options)
        else:
            segments, _ = self.model.transcribe(audio, language=language, **options)
        return clean_text(segment.text for segment in segments), language, chances

    def language_chances(self, audio):
        """How likely each language is for the speech in `audio`: {'en': 0.9, …}. One more pass of the encoder."""
        return dict(self.model.detect_language(audio, vad_filter=True)[2])

    def transcribe(self, data, hint='', language='ru', playback=b''):
        self.warmup()
        import numpy as np
        started = time.perf_counter()
        audio = np.frombuffer(data, dtype='<f4')
        quietest = MIN_PHRASE_RMS
        if playback:
            voice = remove_echo(audio, np.frombuffer(playback, dtype='<f4'))
            # Without an echo the phrase comes back as it was.
            if voice is not audio:
                audio, quietest = voice, ECHO_RESIDUE_RMS
        level = float(np.sqrt(np.mean(audio ** 2))) if len(audio) >= 6400 else 0.0
        if level < quietest:
            text = ''
            language = 'en' if language == 'en' else 'ru'
        else:
            # Rust already checked for voice bursts. A pause can bring the mean level of a
            # quiet phrase below the old cutoff. Lift it before Silero VAD and Whisper,
            # leaving headroom for peaks and bounding the gain on near-silent input.
            if level < QUIET_RMS:
                gain = min(TARGET_RMS / level, 0.95 / float(np.max(np.abs(audio))), MAX_GAIN)
                if gain > 1:
                    audio = audio * gain
            short = self.device == 'cuda' and self.model_name == FAST_TURBO and not repeated_audio(audio)
            wide = len(audio) >= WIDE_SEARCH_SECONDS * 16000 and level >= WIDE_SEARCH_RMS
            room = language
            text, detected, chances = self.decode(audio, hint, room, short, wide)
            if short and repeated_words(text):
                # Only the full window decides whether the speaker really repeated these words.
                text, detected, chances = self.decode(audio, hint, room, False)
            elif self.skips_timestamps(short) and cut_short(text, len(audio)):
                # With timestamps the model reads such a phrase to its end. The longer text is the phrase.
                again = self.decode(audio, hint, room, False, timestamps=True)
                if len(again[0].split()) > len(text.split()):
                    text, detected, chances = again
            language = detected
            # On unclear sound a model can repeat the words it was primed with.
            if hint.strip() and plain_words(text) == plain_words(hint):
                text = ''
            if is_stock(text):
                # A one-language room never asked which language this is. Stock texts are rare: ask now.
                if chances is None:
                    chances = self.language_chances(audio)
                if speech_chance(chances) < STOCK_LANGUAGE_CHANCE:
                    text = ''
        return {'type': 'result', 'text': text, 'seconds': time.perf_counter() - started, 'language': language}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--cuda-lib-dir')
    parser.add_argument('--model', default='auto')
    parser.add_argument('--models-dir', help='where the app keeps the models it downloads')
    parser.add_argument('--ways', default='', help='the app downloaded the libraries in --cuda-lib-dir itself: the ways '
                                                   'of computing to try on the card, such as int8_float16,int8_float32')
    options = parser.parse_args()
    ways = tuple(filter(None, options.ways.split(',')))
    worker = WhisperInference(options.cuda_lib_dir, options.model, options.models_dir, ways)
    channels = [worker]
    output = threading.Lock()

    def emit(value):
        with output:
            print(json.dumps(value, ensure_ascii=False, allow_nan=False), flush=True)

    def run(lane, data, hint, language, playback):
        try:
            result = channels[lane].transcribe(data, hint, language, playback)
            emit(dict(result, lane=lane))
        except Exception as error:
            emit(dict(phrase_facts(ways, error), type='error', lane=lane, message=str(error)[:600]))

    emit({'type': 'ready', 'engine': 'faster-whisper', 'device': worker.device, 'model': options.model})
    with ThreadPoolExecutor(max_workers=2) as pool:
        serve(worker, channels, emit, run, pool)


def serve(worker, channels, emit, run, pool):
    while True:
        header = sys.stdin.buffer.readline(4097)
        if not header:
            return
        command = None
        try:
            if len(header) > 4096 or not header.endswith(b'\n'):
                raise ValueError('invalid_header')
            request = json.loads(header)
            command = request.get('command')
            if command == 'shutdown':
                return
            if command == 'warmup':
                warmed = worker.warmup(request.get('parallel') is True)
                if len(channels) == 1 and worker.model.model.num_workers > 1:
                    channels.append(worker.second_channel())
                emit(dict(warmed, parallel=len(channels) == 2))
            elif command == 'transcribe':
                lane = request.get('lane', 0)
                if type(lane) is not int or not 0 <= lane < len(channels):
                    raise ValueError('invalid_lane')
                hint = request.get('hint', '')
                if not isinstance(hint, str):
                    raise ValueError('invalid_hint')
                language = request.get('language', 'ru')
                if not isinstance(language, str) or language not in LANGUAGES:
                    raise ValueError('invalid_language')
                data = read_audio(sys.stdin.buffer, request.get('samples'))
                playback = read_audio(sys.stdin.buffer, request.get('playback', 0), 332000)
                # The host allows just one outstanding request per lane. A slow
                # microphone must not block reading or replying to a system phrase.
                if len(channels) > 1:
                    pool.submit(run, lane, data, hint, language, playback)
                else:
                    emit(worker.transcribe(data, hint, language, playback))
            else:
                raise ValueError('unknown_command')
        except Exception as error:
            # A failed start says why in one word: the app has words of its own for each.
            facts = getattr(error, 'facts', None)
            if facts is None:
                facts = {'code': 'other'} if command == 'warmup' else phrase_facts(worker.ways, error)
            emit(dict(facts, type='error', message=str(error)[:2000]))
            # Framing or inference failure makes reuse unsafe; the Rust host restarts explicitly.
            return


if __name__ == '__main__':
    main()
