import io
import json
import math
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

from whisper_worker import (WhisperInference, candidate_models, clean_text, pick_language, pick_model, read_audio,
                            trim_repeats)

WORKER = Path(__file__).resolve().with_name('whisper_worker.py')


class ProtocolTests(unittest.TestCase):
    def test_pcm_is_read_exactly_without_eating_next_command(self):
        data = struct.pack('<ff', 0.25, -0.5)
        stream = io.BytesIO(data + b'next\n')
        self.assertEqual(read_audio(stream, 2), data)
        self.assertEqual(stream.read(), b'next\n')

    def test_truncated_payload_is_rejected(self):
        with self.assertRaisesRegex(ValueError, 'truncated'):
            read_audio(io.BytesIO(b'123'), 2)

    def test_invalid_counts_and_nonfinite_audio_are_rejected(self):
        for count in (-1, True, 320001):
            with self.assertRaises(ValueError):
                read_audio(io.BytesIO(), count)
        with self.assertRaisesRegex(ValueError, 'nonfinite'):
            read_audio(io.BytesIO(struct.pack('<f', math.nan)), 1)


class InventedTextTests(unittest.TestCase):
    def test_stock_phrases_whisper_invents_on_noise_are_dropped(self):
        # Each of these appeared in real transcripts of this app with nobody saying it.
        for invented in ('Продолжение следует...',
                         'Пожалуйста, подписывайтесь на наш канал и подписывайтесь на наш канал!',
                         'Субтитры сделал DimaTorzok',
                         'Спасибо за просмотр!',
                         'А-а-а-а-а-а-а-а!'):
            self.assertEqual(clean_text([invented]), '', invented)

    def test_subtitle_credits_with_any_name_are_dropped(self):
        # Whisper small produced these for half a second of quiet speech; the names change every time.
        for invented in ('Редактор субтитров Н.Новикова', 'Редактор субтитров И.Бойкова',
                         'Редактор субтитров А.Семкин Корректор А.Егорова', 'Субтитры создавал DimaTorzok',
                         'Субтитры подогнал «Симон»'):
            self.assertEqual(clean_text([invented]), '', invented)
        self.assertEqual(clean_text(['в Киеве.', 'Редактор субтитров О.Голубкина', 'Корректор В.Сухиашвили']), 'в Киеве.')

    def test_real_sentences_that_resemble_stock_phrases_are_kept(self):
        for spoken in ('Корректор уже посмотрел.', 'Субтитры сделал, осталось озвучить.', 'Субтитры добавил Петя.'):
            self.assertEqual(clean_text([spoken]), spoken)

    def test_only_the_end_of_the_text_is_trimmed(self):
        for parts in (['Мы закончили.', 'Продолжение следует.', 'Завтра сдаём.'],
                      ['Мы закончили.', 'Корректор уже посмотрел.', 'Завтра сдаём.']):
            self.assertEqual(clean_text(parts), ' '.join(parts))

    def test_real_speech_is_kept_word_for_word(self):
        for spoken in ('Ну да.', 'Угу.', 'Ха-ха!',
                       'Спасибо, продолжение следует в следующем спринте.',
                       'Подписывайтесь на наш канал, там выйдет разбор релиза.'):
            self.assertEqual(clean_text([spoken]), spoken)

    def test_an_invented_tail_is_removed_from_real_speech(self):
        self.assertEqual(clean_text([' Мы должны были закончить SSR. ', ' Продолжение следует... ']),
                         'Мы должны были закончить SSR.')

    def test_parts_are_joined_with_single_spaces(self):
        self.assertEqual(clean_text([' Первый пункт сделан. ', '', ' Второй нет.']), 'Первый пункт сделан. Второй нет.')


class DeviceTests(unittest.TestCase):
    def test_without_nvidia_libraries_the_worker_starts_on_the_processor(self):
        # The app leaves out the folder when it holds no NVIDIA libraries.
        started = subprocess.run([sys.executable, '-X', 'utf8', str(WORKER), '--model', 'auto'],
                                 input=b'{"command": "shutdown"}\n', capture_output=True, timeout=60)
        self.assertTrue(started.stdout, started.stderr.decode(errors='replace'))
        ready = json.loads(started.stdout.splitlines()[0])
        self.assertEqual((ready['type'], ready['device']), ('ready', 'cpu'))

    def test_on_windows_the_folder_with_nvidia_libraries_selects_the_graphics_card(self):
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(sys, 'platform', 'win32'):
            self.assertEqual(WhisperInference(folder).device, 'cuda')


class ModelChoiceTests(unittest.TestCase):
    def test_automatic_choice_prefers_the_most_accurate_model_on_a_graphics_card(self):
        self.assertEqual(candidate_models('auto', 'cuda'), ['large-v3-turbo', 'large-v3', 'medium', 'small'])
        self.assertEqual(candidate_models(' AUTO ', 'cuda'), candidate_models('auto', 'cuda'))
        self.assertEqual(candidate_models(None, 'cuda'), candidate_models('auto', 'cuda'))

    def test_automatic_choice_keeps_up_with_speech_on_a_processor(self):
        # Without a graphics card the larger models transcribe slower than people speak.
        self.assertEqual(candidate_models('auto', 'cpu'), ['small', 'medium', 'large-v3-turbo', 'large-v3'])

    def test_an_explicit_model_is_the_only_candidate(self):
        self.assertEqual(candidate_models('medium', 'cpu'), ['medium'])
        self.assertEqual(candidate_models(r' D:\models\my-whisper ', 'cuda'), [r'D:\models\my-whisper'])

    def test_the_first_model_present_on_this_computer_is_loaded(self):
        tried = []

        def load(name):
            tried.append(name)
            if name != 'medium':
                raise OSError(f'{name} is not downloaded')
            return f'loaded {name}'

        self.assertEqual(pick_model(candidate_models('auto', 'cuda'), load), ('medium', 'loaded medium'))
        self.assertEqual(tried, ['large-v3-turbo', 'large-v3', 'medium'])

    def test_a_missing_model_is_named_in_the_error(self):
        def load(name):
            raise OSError('no such file')

        with self.assertRaisesRegex(RuntimeError, 'large-v3-turbo'):
            pick_model(['large-v3-turbo'], load)


class Segment:
    def __init__(self, text):
        self.text = text


class Info:
    """What faster-whisper's transcribe tells about the language besides the segments."""

    def __init__(self, language, all_language_probs):
        self.language, self.all_language_probs = language, all_language_probs


class RecordingModel:
    """Stands in for the neural network only: the worker's own decisions stay real."""

    def __init__(self, texts, probabilities=()):
        self.texts = texts
        self.calls = []
        # Language chances as faster-whisper reports them: (code, probability) pairs, the likeliest first.
        self.probabilities = list(probabilities)
        self.detections = 0

    def transcribe(self, audio, **options):
        self.calls.append(options)
        language = options['language']
        if language is None:
            # Asked to detect, a model on its own names the likeliest of all languages.
            self.detections += 1
            language = self.probabilities[0][0] if self.probabilities else 'ru'
        return (Segment(text) for text in self.texts), Info(language, self.probabilities)


def speech_like(seconds=1.0):
    count = int(16000 * seconds)
    return struct.pack(f'<{count}f', *([0.1, -0.1] * (count // 2)))


class DecodingTests(unittest.TestCase):
    def worker(self, texts, device='cuda'):
        worker = WhisperInference(None, 'auto')
        worker.device = device
        worker.model, worker.model_name = RecordingModel(texts), 'small'
        return worker

    def test_terms_from_the_user_reach_the_recogniser_as_hotwords(self):
        worker = self.worker([' Сделали SSR. '])
        result = worker.transcribe(speech_like(), ' SSR, метатеги ')
        self.assertEqual(result['text'], 'Сделали SSR.')
        self.assertEqual(worker.model.calls[0]['hotwords'], 'SSR, метатеги')
        self.assertEqual(worker.model.calls[0]['language'], 'ru')

    def test_the_hint_coming_back_as_text_is_not_speech(self):
        # On unclear sound a model can repeat what it was primed with.
        echo = self.worker([' SSR, метатеги, спринт. '])
        self.assertEqual(echo.transcribe(speech_like(), 'SSR, метатеги, спринт')['text'], '')
        said = self.worker([' Сделали SSR. '])
        self.assertEqual(said.transcribe(speech_like(), 'SSR, метатеги, спринт')['text'], 'Сделали SSR.')

    def test_without_terms_no_hotwords_are_sent(self):
        worker = self.worker([' Текст. '])
        worker.transcribe(speech_like(), '   ')
        self.assertIsNone(worker.model.calls[0]['hotwords'])

    def test_each_phrase_is_decoded_on_its_own(self):
        # Carrying text between phrases lets one invented phrase repeat for minutes.
        worker = self.worker([' Текст. '])
        worker.transcribe(speech_like(), '')
        self.assertIs(worker.model.calls[0]['condition_on_previous_text'], False)
        self.assertIs(worker.model.calls[0]['vad_filter'], True)

    def test_the_wider_search_runs_only_where_it_is_fast(self):
        gpu, cpu = self.worker([' Текст. ']), self.worker([' Текст. '], device='cpu')
        gpu.transcribe(speech_like(), '')
        cpu.transcribe(speech_like(), '')
        self.assertEqual((gpu.model.calls[0]['beam_size'], cpu.model.calls[0]['beam_size']), (5, 1))

    def test_silence_and_fragments_never_reach_the_model(self):
        worker = self.worker([' Продолжение следует... '])
        self.assertEqual(worker.transcribe(struct.pack('<16000f', *([0.0] * 16000)), '')['text'], '')
        self.assertEqual(worker.transcribe(speech_like(0.2), '')['text'], '')
        self.assertEqual(worker.model.calls, [])

    def test_the_loaded_model_is_reported(self):
        self.assertEqual(self.worker([]).warmup()['model'], 'small')


def silence():
    return struct.pack('<16000f', *([0.0] * 16000))


class LanguageTests(unittest.TestCase):
    def worker(self, texts, probabilities=()):
        worker = WhisperInference(None, 'auto')
        worker.model, worker.model_name = RecordingModel(texts, probabilities), 'small'
        return worker

    def test_a_phrase_in_a_one_language_room_is_decoded_in_that_language(self):
        # The detector would pick the other language: a one-language room never asks it.
        for language, other in (('ru', 'en'), ('en', 'ru')):
            worker = self.worker([' Text. '], [(other, 0.9), (language, 0.1)])
            result = worker.transcribe(speech_like(), '', language)
            self.assertEqual(worker.model.calls[0]['language'], language)
            self.assertEqual(worker.model.detections, 0)
            self.assertEqual(result['language'], language)

    def test_a_mixed_room_decodes_each_phrase_in_its_more_likely_language(self):
        # The language is told in the same pass that decodes the phrase.
        worker = self.worker([' Hello. '], [('en', 0.6), ('de', 0.3), ('ru', 0.1)])
        result = worker.transcribe(speech_like(), '', 'ru+en')
        self.assertEqual([call['language'] for call in worker.model.calls], [None])
        self.assertEqual((result['text'], result['language']), ('Hello.', 'en'))

    def test_a_model_that_names_another_language_still_decodes_russian_or_english(self):
        worker = self.worker([' Привет. '], [('uk', 0.7), ('ru', 0.2), ('en', 0.1)])
        result = worker.transcribe(speech_like(), '', 'ru+en')
        self.assertEqual([call['language'] for call in worker.model.calls], [None, 'ru'])
        self.assertEqual((result['text'], result['language']), ('Привет.', 'ru'))

    def test_the_choice_is_only_between_russian_and_english(self):
        self.assertEqual(pick_language([('uk', 0.7), ('ru', 0.2), ('en', 0.1)]), 'ru')
        self.assertEqual(pick_language([('de', 0.9), ('en', 0.05), ('ru', 0.01)]), 'en')
        self.assertEqual(pick_language([]), 'ru')

    def test_silence_in_a_mixed_room_skips_language_detection(self):
        worker = self.worker([' Продолжение следует... '], [('en', 1.0)])
        result = worker.transcribe(silence(), '', 'ru+en')
        self.assertEqual((result['text'], result['language']), ('', 'ru'))
        self.assertEqual((worker.model.calls, worker.model.detections), ([], 0))

    def test_an_unknown_language_in_the_header_is_refused(self):
        # Two samples are promised and none sent: the refusal comes before the sound is read.
        finished = subprocess.run([sys.executable, '-X', 'utf8', str(WORKER), '--model', 'auto'],
                                  input=b'{"command": "transcribe", "samples": 2, "language": "de"}\n',
                                  capture_output=True, timeout=60)
        lines = finished.stdout.splitlines()
        self.assertEqual(len(lines), 2, finished.stderr.decode(errors='replace'))
        self.assertEqual(json.loads(lines[1]), {'type': 'error', 'message': 'invalid_language'})


class FakeNetwork:
    """The CTranslate2 network inside faster-whisper: language chances for one encoded window."""

    def __init__(self, chances):
        self.chances = chances

    def detect_language(self, encoded):
        return [[(f'<|{code}|>', chance) for code, chance in self.chances]]


class FakeWhisperModel:
    """faster-whisper 1.2.1 where the worker hooks in. Without a language, transcribe asks detect_language,
    which encodes the first 30 seconds of frames; then the decoder encodes the frames without the last one,
    as generate_segments does. Each encoding is counted."""

    def __init__(self, chances):
        self.model = FakeNetwork(chances)
        self.encoded = []

    def encode(self, features):
        self.encoded.append(features)
        return f'окно {len(self.encoded)}'

    def detect_language(self, audio=None, features=None, vad_filter=False, vad_parameters=None,
                        language_detection_segments=1, language_detection_threshold=0.5):
        from faster_whisper.audio import pad_or_trim
        encoded = self.encode(pad_or_trim(features[..., :3000]))
        chances = [(token[2:-2], chance) for token, chance in self.model.detect_language(encoded)[0]]
        return chances[0][0], chances[0][1], chances

    def transcribe(self, audio, language=None, **options):
        import numpy as np
        from faster_whisper.audio import pad_or_trim
        # Frames every 10 ms, as Whisper's features: two phrases of different sound differ here too.
        frames = len(audio) // 160 + 1
        features = np.tile(np.resize(audio[::160], frames), (80, 1))
        chances = None
        if language is None:
            language, _, chances = self.detect_language(features=features, language_detection_segments=1,
                                                        language_detection_threshold=0.5)
        encoded = self.encode(pad_or_trim(features[:, :features.shape[-1] - 1]))
        return iter([Segment(f' {language}, {encoded}. ')]), Info(language, chances)


class PairModelTests(unittest.TestCase):
    """The model the worker loads tells Russian from English in the pass that decodes the phrase."""

    def worker(self, chances):
        from whisper_worker import pair_language_model
        worker = WhisperInference(None, 'auto')
        worker.model, worker.model_name = pair_language_model(FakeWhisperModel)(chances), 'small'
        return worker

    def test_a_mixed_room_encodes_each_phrase_once(self):
        worker = self.worker([('en', 0.6), ('de', 0.3), ('ru', 0.1)])
        result = worker.transcribe(speech_like(), '', 'ru+en')
        self.assertEqual((result['text'], result['language']), ('en, окно 1.', 'en'))
        self.assertEqual(len(worker.model.encoded), 1)

    def test_the_choice_stays_between_russian_and_english(self):
        worker = self.worker([('uk', 0.7), ('ru', 0.2), ('en', 0.1)])
        result = worker.transcribe(speech_like(), '', 'ru+en')
        self.assertEqual((result['text'], result['language']), ('ru, окно 1.', 'ru'))
        self.assertEqual(len(worker.model.encoded), 1)

    def test_each_phrase_is_decoded_from_its_own_sound(self):
        # What the language check encoded serves only the sound it was made from.
        worker = self.worker([('en', 0.9), ('ru', 0.1)])
        worker.transcribe(speech_like(1.0), '', 'ru+en')
        second = worker.transcribe(speech_like(2.0), '', 'ru')
        self.assertEqual(second['text'], 'ru, окно 2.')
        self.assertEqual(len(worker.model.encoded), 2)


class RepeatTests(unittest.TestCase):
    def test_a_word_stuck_on_repeat_keeps_three_repeats(self):
        self.assertEqual(trim_repeats('Это моя ' + 'сестра, ' * 50 + 'сестра.'), 'Это моя сестра, сестра, сестра…')

    def test_a_stuck_group_of_words_keeps_three_repeats(self):
        self.assertEqual(trim_repeats('Я не знаю. ' * 8 + 'Ладно.'), 'Я не знаю. Я не знаю. Я не знаю… Ладно.')

    def test_ordinary_repeats_stay(self):
        for text in ('Да, да, да.', 'Нет, нет, нет, нет.', 'Very, very good.'):
            self.assertEqual(trim_repeats(text), text)

    def test_a_drill_of_up_to_seven_repeats_stays(self):
        # On the lesson of 5 December people repeated a word up to five times; the decoding loops ran 14 to 112 times.
        for text in ('Да, да, да, да, да.', 'Sister, ' * 6 + 'sister.'):
            self.assertEqual(trim_repeats(text), text)

    def test_a_stretched_letter_is_shortened(self):
        self.assertEqual(trim_repeats('Вау' + 'у' * 30 + '!'), 'Ваууу!')
        self.assertEqual(trim_repeats('Счёт 1000000.'), 'Счёт 1000000.')
        self.assertEqual(trim_repeats('Ссылка класс, ааааа.'), 'Ссылка класс, ааааа.')

    def test_repeats_are_trimmed_across_parts(self):
        self.assertEqual(clean_text(['сестра'] * 10), 'сестра сестра сестра…')


if __name__ == '__main__':
    unittest.main()
