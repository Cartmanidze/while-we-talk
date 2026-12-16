"""Local inference. Rust owns devices, phrase boundaries, context and providers."""
import argparse
import json
import os
from pathlib import Path
import re
import sys
import time

# "auto" loads the first of these that is already on this computer.
AUTO_MODELS = {
    # Best for live speech first: turbo is nearly as accurate as large-v3 and several times faster.
    'cuda': ('large-v3-turbo', 'large-v3', 'medium', 'small'),
    # Without a graphics card the larger models transcribe slower than people speak.
    'cpu': ('small', 'medium', 'large-v3-turbo', 'large-v3'),
}

# Stock phrases Whisper produces for noise, breath and music: they come from the subtitles
# it was trained on. A phrase is dropped only when it is the whole text or ends it, never
# in the middle of speech.
INVENTED = [re.compile(pattern) for pattern in (
    r'продолжение следует',
    r'(пожалуйста )?(подписывайтесь|подпишитесь) на (наш |мой )?канал'
    r'( и (подписывайтесь на (наш |мой )?канал|ставьте лайк\w*))*',
    r'(ставьте|поставьте) лайк\w*( и подписывайтесь на (наш |мой )?канал)?',
    # Subtitle credits. The invented author is a nickname; a sentence about a real person stays.
    r'субтитры (сделал|делал|создал|создавал|подготовил|подогнал|добавил) (\w*[a-z]\w*|симон)',
    r'редактор субтитров( \w+){1,3}( корректор( \w+){1,3})?',
    r'спасибо за просмотр',
    r'thanks? (you )?for watching',
)]

# Speech languages a room can choose. In "ru+en" each phrase is decoded in the more likely of the two.
LANGUAGES = ('ru', 'en', 'ru+en')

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


def allowed_tokens(samples):
    """How many tokens one pass may write for a phrase of `samples`."""
    return TOKENS_BASE + int(TOKENS_PER_SECOND * samples / 16000)


def read_audio(stream, count):
    if type(count) is not int or not 0 <= count <= 320000:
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


def plain_words(text):
    return ' '.join(re.sub(r'[^\w\s]', ' ', text.lower().replace('ё', 'е')).split())


def is_invented(text):
    plain = plain_words(text)
    if any(pattern.fullmatch(plain) for pattern in INVENTED):
        return True
    # One sound stretched over the whole phrase, such as "А-а-а-а-а!".
    letters = re.sub(r'[\W\d_]', '', plain)
    return len(letters) >= 4 and len(set(letters)) == 1


def clean_text(parts):
    kept = [part for part in (part.strip() for part in parts) if part]
    # Invented phrases come at the end of what the model returns. A credit may span two parts:
    # "Редактор субтитров …" followed by "Корректор …".
    while kept:
        if is_invented(kept[-1]):
            del kept[-1:]
        elif len(kept) > 1 and is_invented(f'{kept[-2]} {kept[-1]}'):
            del kept[-2:]
        else:
            break
    return trim_repeats(' '.join(kept))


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

        def detect_language(self, audio=None, features=None, vad_filter=False, vad_parameters=None,
                            language_detection_segments=1, language_detection_threshold=0.5):
            if features is None:
                _, _, chances = super().detect_language(audio, features, vad_filter, vad_parameters,
                                                        language_detection_segments, language_detection_threshold)
            else:
                # Cut as faster-whisper's decoder cuts it: the frames without the last one, padded to 30 seconds.
                window = pad_or_trim(features[..., :max(features.shape[-1] - 1, 0)])
                encoded = super().encode(window)
                self._first_window = (window, encoded)
                chances = [(token[2:-2], chance) for token, chance in self.model.detect_language(encoded)[0]]
            language = pick_language(chances)
            return language, dict(chances).get(language, 0.0), chances

        def encode(self, features):
            # The same frames give the same encoding: any other sound is encoded anew.
            remembered = self._first_window
            if remembered is not None and np.array_equal(remembered[0], features):
                return remembered[1]
            return super().encode(features)

    return PairLanguageModel


def candidate_models(choice, device):
    choice = (choice or 'auto').strip()
    return list(AUTO_MODELS[device]) if choice.lower() == 'auto' else [choice]


def pick_model(candidates, load):
    """Returns (name, model) for the first candidate that `load` can open."""
    failures = []
    for name in candidates:
        try:
            return name, load(name)
        except Exception as error:
            failures.append(f'{name}: {str(error)[:120]}')
    raise RuntimeError('Не удалось загрузить модель распознавания. Проверь, что она скачана на этот компьютер. '
                       + ' | '.join(failures))


def model_location(name):
    """A model name, a folder, or "owner/repository::folder" for a model kept in a subfolder of a downloaded repository."""
    if '::' in name:
        from huggingface_hub import snapshot_download
        repository, folder = name.split('::', 1)
        return str(Path(snapshot_download(repository, local_files_only=True)) / folder)
    return name


class WhisperInference:
    def __init__(self, cuda_lib_dir, choice='auto'):
        self.model = None
        self.model_name = None
        self.choice = choice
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

    def warmup(self):
        if self.model is not None:
            return {'type': 'warmup', 'load_seconds': 0.0, 'warmup_seconds': 0.0, 'model': self.model_name}
        started = time.perf_counter()
        import numpy as np
        from faster_whisper import WhisperModel
        loaded = started
        PairLanguageModel = pair_language_model(WhisperModel)

        def load(name):
            nonlocal loaded
            model = PairLanguageModel(model_location(name), device=self.device,
                                 compute_type='float16' if self.device == 'cuda' else 'int8',
                                 cpu_threads=8, local_files_only=True)
            loaded = time.perf_counter()
            # The first pass is part of loading: a model that does not fit in memory fails here,
            # and the next candidate gets its chance.
            segments, _ = model.transcribe(np.zeros(16000, dtype=np.float32), language='ru', beam_size=1,
                                           vad_filter=False, condition_on_previous_text=False)
            list(segments)
            return model

        self.model_name, self.model = pick_model(candidate_models(self.choice, self.device), load)
        return {'type': 'warmup', 'load_seconds': loaded - started, 'warmup_seconds': time.perf_counter() - loaded,
                'model': self.model_name}

    def prompt_tokens(self, hint):
        """How many tokens a request to the model starts with. faster-whisper builds that start itself, so the
        count stays right when the library changes it. The language does not change the length."""
        from faster_whisper.tokenizer import Tokenizer
        tokenizer = Tokenizer(self.model.hf_tokenizer, self.model.model.is_multilingual, task='transcribe', language='en')
        return len(self.model.get_prompt(tokenizer, [], hotwords=hint.strip() or None))

    def token_limit(self, samples, hint):
        """What to ask faster-whisper for (`max_new_tokens`), so that one pass may write `allowed_tokens`.
        CTranslate2 ends a pass at half of the start of the request and the tokens asked for, counted together,
        and one token past what was asked: asked for X after a start of P tokens, a pass writes
        min(X + 1, (P + X) // 2). Measured with CTranslate2 4.7.1 on 16 December 2026, 44 pairs of P and X.
        So after a short start twice the tokens are asked for, less the start. Never less than the tokens
        themselves: a library that counts differently must not cut speech. Never more than the model's window
        has left after the start: asked for more, faster-whisper raises an error."""
        allowed, start = allowed_tokens(samples), self.prompt_tokens(hint)
        return min(max(allowed, 2 * allowed - start), self.model.max_length - start)

    def transcribe(self, data, hint='', language='ru'):
        self.warmup()
        import numpy as np
        started = time.perf_counter()
        audio = np.frombuffer(data, dtype='<f4')
        if len(audio) < 6400 or float(np.sqrt(np.mean(audio ** 2))) < 0.002:
            text = ''
            language = 'en' if language == 'en' else 'ru'
        else:
            # Each phrase is decoded on its own: text carried between phrases lets one invented
            # phrase repeat for minutes. The wide search is used only where it is fast.
            options = dict(beam_size=5 if self.device == 'cuda' else 1, vad_filter=True, condition_on_previous_text=False,
                           temperature=(0.0, 0.2, 0.4), hotwords=hint.strip() or None,
                           max_new_tokens=self.token_limit(len(audio), hint))
            if language == 'ru+en':
                # Forced to the wrong language Whisper translates the phrase, so each one is decoded
                # in the language it is more likely spoken in. The loaded model tells it in the same pass.
                segments, info = self.model.transcribe(audio, language=None, **options)
                language = info.language
                if language not in ('ru', 'en'):
                    # A model without that choice named another language.
                    language = pick_language(info.all_language_probs or ())
                    segments, _ = self.model.transcribe(audio, language=language, **options)
            else:
                segments, _ = self.model.transcribe(audio, language=language, **options)
            text = clean_text(segment.text for segment in segments)
            # On unclear sound a model can repeat the words it was primed with.
            if hint.strip() and plain_words(text) == plain_words(hint):
                text = ''
        return {'type': 'result', 'text': text, 'seconds': time.perf_counter() - started, 'language': language}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--cuda-lib-dir')
    parser.add_argument('--model', default='auto')
    options = parser.parse_args()
    worker = WhisperInference(options.cuda_lib_dir, options.model)

    def emit(value):
        print(json.dumps(value, ensure_ascii=False, allow_nan=False), flush=True)

    emit({'type': 'ready', 'engine': 'faster-whisper', 'device': worker.device, 'model': options.model})
    while True:
        header = sys.stdin.buffer.readline(4097)
        if not header:
            return
        try:
            if len(header) > 4096 or not header.endswith(b'\n'):
                raise ValueError('invalid_header')
            request = json.loads(header)
            command = request.get('command')
            if command == 'shutdown':
                return
            if command == 'warmup':
                emit(worker.warmup())
            elif command == 'transcribe':
                hint = request.get('hint', '')
                if not isinstance(hint, str):
                    raise ValueError('invalid_hint')
                language = request.get('language', 'ru')
                if not isinstance(language, str) or language not in LANGUAGES:
                    raise ValueError('invalid_language')
                emit(worker.transcribe(read_audio(sys.stdin.buffer, request.get('samples')), hint, language))
            else:
                raise ValueError('unknown_command')
        except Exception as error:
            emit({'type': 'error', 'message': str(error)[:600]})
            # Framing or inference failure makes reuse unsafe; the Rust host restarts explicitly.
            return


if __name__ == '__main__':
    main()
