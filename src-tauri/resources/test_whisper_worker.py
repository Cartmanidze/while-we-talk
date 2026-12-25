import io
import json
import math
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import time
import types
import unittest
from unittest import mock
import weakref

from whisper_worker import (StartError, WhisperInference, allowed_tokens, candidate_models, card_failure, clean_text,
                            model_failure, model_location, open_nvidia_library, pick_language, pick_model, probe_phrase,
                            read_audio, reads_right, thread_count, trim_repeats)

WORKER = Path(__file__).resolve().with_name('whisper_worker.py')


class ProtocolTests(unittest.TestCase):
    def test_out_of_order_results_keep_their_audio_language_and_reference(self):
        import threading
        import whisper_worker
        ready = threading.Event()
        mic, system, reference = (struct.pack('<f', value) for value in (0.25, 0.5, 0.125))
        def line(**info):
            return (json.dumps(info) + '\n').encode()
        requests = (line(command='warmup', parallel=True)
                    + line(command='transcribe', lane=1, language='en', samples=1, playback=1) + mic + reference
                    + line(command='transcribe', lane=0, language='ru', samples=1) + system
                    + line(command='shutdown'))

        class Engine:
            device = 'cuda'
            model = types.SimpleNamespace(model=types.SimpleNamespace(num_workers=2))

            def warmup(self, parallel):
                return {'type': 'warmup'}

            def second_channel(self):
                return Engine()

            def transcribe(self, audio, hint, language, playback):
                if audio == mic:
                    if not ready.wait(2):
                        raise TimeoutError('the second channel never started')
                    self_test.assertEqual(playback, reference)
                else:
                    self_test.assertEqual((audio, playback), (system, b''))
                return {'type': 'result', 'language': language}

        class Output(io.StringIO):
            def write(self, data):
                result = super().write(data)
                if '"lane": 0' in data:
                    ready.set()
                return result

        self_test = self
        stdout = Output()
        with mock.patch.object(sys, 'stdin', types.SimpleNamespace(buffer=io.BytesIO(requests))), \
                mock.patch.object(sys, 'stdout', stdout), mock.patch.object(sys, 'argv', [str(WORKER)]), \
                mock.patch.object(whisper_worker, 'WhisperInference', return_value=Engine()):
            whisper_worker.main()
        replies = [json.loads(row) for row in stdout.getvalue().splitlines()]
        self.assertTrue(replies[1]['parallel'])
        self.assertEqual([(r['lane'], r['language']) for r in replies[2:]], [(0, 'ru'), (1, 'en')])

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

    def test_infinity_is_rejected_and_the_longest_phrase_passes(self):
        with self.assertRaisesRegex(ValueError, 'nonfinite'):
            read_audio(io.BytesIO(struct.pack('<3f', 0.1, math.inf, 0.2)), 3)
        data = speech_like(20.0)
        self.assertEqual(read_audio(io.BytesIO(data), 320000), data)


class EchoTests(unittest.TestCase):
    def setUp(self):
        import numpy as np
        self.rng = np.random.default_rng(42)
        self.output = self.rng.normal(0, .04, 64000).astype('<f4')
        self.mic = self.rng.normal(0, .0016, 48000).astype('<f4')

    def test_same_loudness_or_same_text_is_not_evidence_of_echo(self):
        import whisper_worker
        import numpy as np
        voice = np.tile(np.linspace(.1, .6, 160, dtype='f4'), 300)
        mic = self.mic * voice
        output = self.output.copy()
        output[-len(mic):] *= voice
        self.assertIs(whisper_worker.remove_echo(mic, output), mic)

    def test_delayed_echo_including_reflections_is_removed_but_quiet_speech_survives(self):
        import whisper_worker
        import numpy as np
        echo = sum(self.output[i:i + len(self.mic)] * gain
                   for i, gain in [(11000, .15), (10728, .081), (10312, .0495), (9816, .027)])
        echo = np.convolve(echo, np.ones(4)/4, 'same').astype('f4')
        clean = whisper_worker.remove_echo(echo + self.mic, self.output)
        self.assertLess(float(np.linalg.norm(clean - self.mic)), .12 * np.linalg.norm(self.mic))

    def test_an_inverted_copy_is_silence_and_a_partial_match_keeps_the_other_voice(self):
        import whisper_worker
        import numpy as np
        echo = -.2 * self.output[16000:]
        self.assertLess(float(np.max(np.abs(whisper_worker.remove_echo(echo, self.output)))), .0001)
        mixed = echo.copy()
        mixed[-5000:] += self.mic[-5000:]
        clean = whisper_worker.remove_echo(mixed, self.output)
        self.assertLess(np.linalg.norm(clean[-5000:] - self.mic[-5000:]), .1 * np.linalg.norm(self.mic[-5000:]))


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

    def test_subtitle_credits_in_any_verb_form_are_dropped(self):
        # «Субтитры подогнали Симон.» came out of a run on noise alone.
        for invented in ('Субтитры подогнали Симон.', 'Субтитры сделала DimaTorzok', 'Субтитры создавали DimaTorzok'):
            self.assertEqual(clean_text([invented]), '', invented)
        for spoken in ('Субтитры подогнали, осталось проверить.', 'Субтитры добавили вчера.'):
            self.assertEqual(clean_text([spoken]), spoken)

    def test_a_text_without_a_letter_or_a_digit_is_empty(self):
        # On noise a model once returned a single full stop.
        for nothing in ('.', '...', '— ?!', '♪'):
            self.assertEqual(clean_text([nothing]), '', nothing)
        self.assertEqual(clean_text(['— 100.']), '— 100.')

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

    def test_without_timestamps_the_invented_tail_can_share_a_segment_with_speech(self):
        self.assertEqual(clean_text(['Проверим отчёт. Продолжение следует...']), 'Проверим отчёт.')
        self.assertEqual(clean_text(['Are we done? Thanks for watching!']), 'Are we done?')
        self.assertEqual(clean_text(['Готово. Редактор субтитров Н. Новикова Корректор А. Кулаков']), 'Готово.')
        self.assertEqual(clean_text(['Да. Продолжение следует. Уже завтра.']), 'Да. Продолжение следует. Уже завтра.')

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
    def test_portable_turbo_is_first_only_on_cuda_and_manual_choices_stay_explicit(self):
        import whisper_worker
        with tempfile.TemporaryDirectory() as root, mock.patch.object(whisper_worker, '__file__', str(Path(root) / WORKER.name)):
            self.assertEqual(candidate_models('auto', 'cuda')[0], 'large-v3-turbo')
            model = Path(root) / 'large-v3-turbo'
            model.mkdir()
            (model / 'model.bin').touch()
            self.assertEqual(candidate_models('auto', 'cuda')[:2], ['large-v3-turbo-fast', 'large-v3-turbo'])
            self.assertEqual(candidate_models('auto', 'cpu')[0], 'small')
            self.assertEqual(candidate_models('large-v3-turbo', 'cuda'), ['large-v3-turbo'])
            self.assertEqual(candidate_models('small', 'cuda'), ['small'])
            for name in ('large-v3-turbo-fast', 'large-v3-turbo'):
                self.assertEqual(whisper_worker.model_location(name), str(model))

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

    def test_the_folder_of_the_app_comes_before_the_common_one(self):
        with tempfile.TemporaryDirectory(prefix='Анна Тест ') as models:
            own = Path(models) / 'small'
            own.mkdir()
            self.assertEqual(model_location('small', models), 'small', 'an empty folder is no model')
            (own / 'model.bin').touch()
            self.assertEqual(model_location('small', models), str(own))
            self.assertEqual(model_location('medium', models), 'medium')
            self.assertEqual(model_location('small'), 'small')
            # A folder the user named is not looked for among the models of the app.
            self.assertEqual(model_location(str(own), models), str(own))

    def test_with_the_libraries_of_the_app_turbo_is_the_only_choice(self):
        self.assertEqual(candidate_models('auto', 'cuda', downloaded=True), ['large-v3-turbo-fast'])
        self.assertEqual(candidate_models(' AUTO ', 'cuda', downloaded=True), ['large-v3-turbo-fast'])
        # The check of a card runs on the model that works now.
        self.assertEqual(candidate_models('small', 'cuda', downloaded=True), ['small'])

    def test_turbo_of_the_app_changes_nothing_for_others(self):
        with tempfile.TemporaryDirectory(prefix='Анна Тест ') as models:
            turbo = Path(models) / 'large-v3-turbo'
            turbo.mkdir()
            (turbo / 'model.bin').touch()
            # Both names of Turbo lie in one folder.
            for name in ('large-v3-turbo-fast', 'large-v3-turbo'):
                self.assertEqual(model_location(name, models), str(turbo))
            self.assertEqual(candidate_models('auto', 'cuda')[0], 'large-v3-turbo')
            self.assertEqual(candidate_models('auto', 'cpu')[0], 'small')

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
        self.assertEqual(facts({'small': absent, 'medium': broken, 'large-v3': memory}),
                         dict(code='model_broken', model='medium', own=False))
        self.assertEqual(facts({'small': absent, 'large-v3': memory}), dict(code='no_memory', model='large-v3', own=False))
        # The model the app downloaded decides, whatever else lies on the computer.
        self.assertEqual(facts({'medium': broken, 'small': memory}, own={'small'}),
                         dict(code='no_memory', model='small', own=True))
        # What lies in the folder of the app is never "not downloaded".
        self.assertEqual(facts({'small': absent}, own={'small'}), dict(code='model_broken', model='small', own=True))

    def test_a_name_nobody_knows_is_not_found_and_a_torn_file_is_broken(self):
        self.assertEqual(model_failure(ValueError("Invalid model size 'smal', expected one of: tiny"), False), 'no_model')
        self.assertEqual(model_failure(json.JSONDecodeError('Expecting value', '', 0), False), 'model_broken')
        # Windows tells about it in the language of the computer.
        for error in (MemoryError(), RuntimeError('bad allocation'), RuntimeError('std::bad_alloc'),
                      RuntimeError('CUDA failed with error out of memory'),
                      ImportError('DLL load failed while importing _ext: The paging file is too small for this operation to complete.'),
                      ImportError('DLL load failed while importing _ext: Файл подкачки слишком мал для завершения операции.')):
            self.assertEqual(model_failure(error, False), 'no_memory', error)

    def test_a_graphics_card_that_does_not_work_is_not_a_broken_model(self):
        # Otherwise the app would offer to download a model again and again.
        for text in ('CUDA failed with error no CUDA-capable device is detected',
                     'Library cublas64_12.dll is not found or cannot be loaded',
                     'parallel_for failed: cudaErrorNoKernelImageForDevice: no kernel image is available for execution on the device',
                     'This CTranslate2 package was not compiled with CUDA support',
                     'Requested float16 compute type, but the target device or backend do not support efficient float16 '
                     'computation.'):
            for own in (False, True):
                self.assertEqual(model_failure(RuntimeError(text), own), 'other', text)
        self.assertEqual(model_failure(RuntimeError(r"Unable to open file 'model.bin' in model 'D:\cuda\small'"), False),
                         'model_broken')

    def test_the_troubles_of_a_card_with_the_libraries_of_the_app_are_told_apart(self):
        no_card = RuntimeError('CUDA failed with error no CUDA-capable device is detected')
        no_driver = RuntimeError('CUDA failed with error CUDA driver version is insufficient for CUDA runtime version')
        full = RuntimeError('CUDA failed with error out of memory')
        full_too = RuntimeError('cuBLAS failed with status CUBLAS_STATUS_ALLOC_FAILED')
        torn = RuntimeError("Unable to open file 'model.bin' in model 'D:\\cuda\\large-v3-turbo'")
        other = RuntimeError('CUDA failed with error unknown error')
        for error, code in ((no_card, 'no_card'), (no_driver, 'no_card'), (full, 'card_memory'), (full_too, 'card_memory'),
                            (MemoryError(), 'no_memory'), (torn, 'model_broken'), (other, 'other')):
            self.assertEqual(card_failure(error, True), code, error)
        # With one's own folder of NVIDIA the words stay as they were.
        self.assertEqual([model_failure(error, True) for error in (no_card, no_driver, full, MemoryError(), torn, other)],
                         ['other', 'other', 'no_memory', 'no_memory', 'model_broken', 'other'])

    def test_the_processor_gets_no_more_threads_than_it_has_cores(self):
        self.assertEqual([thread_count(cores) for cores in (None, 1, 4, 8, 16)], [8, 1, 4, 8, 8])


class ProbedModel:
    """faster-whisper's model on a card that computes right or wrong, depending on the way. `texts`: what the first pass
    reads with each way; an error is raised instead. Remembers how each model was asked for and how many lived then."""
    texts, loads, sounds = {}, [], []
    alive = weakref.WeakSet()

    def __init__(self, location, device, compute_type, num_workers, **options):
        ProbedModel.loads.append((location, device, compute_type, num_workers, len(ProbedModel.alive)))
        ProbedModel.alive.add(self)
        self.way = compute_type
        self.model = types.SimpleNamespace(num_workers=num_workers)

    def transcribe(self, audio, **options):
        ProbedModel.sounds.append(audio)
        text = self.texts[self.way]
        if isinstance(text, Exception):
            raise text
        return iter([Segment(text)]), Info('ru', None)


class ProbeTests(unittest.TestCase):
    """The first pass on a card whose libraries the app has downloaded."""
    WAYS = ('int8_float16', 'int8_float32')
    RIGHT, WRONG = ' Сцены показывают на пирамидах, и разные пирамиды освещаются.', '!!!!!!!!!!!!!!!!'
    UNKNOWN_WAY = ValueError('Requested int8_float16 compute type, but the target device or backend do not support '
                             'efficient int8_float16 computation.')

    def warmup(self, first, second='', ways=WAYS, choice='small', parallel=False):
        """The worker and its answer. The two ways of computing read `first` and `second`."""
        import faster_whisper
        import whisper_worker
        ProbedModel.texts = {'int8_float16': first, 'int8_float32': second, 'float16': first}
        ProbedModel.loads, ProbedModel.sounds, ProbedModel.alive = [], [], weakref.WeakSet()
        worker = WhisperInference(None, choice, None, ways)
        worker.device = 'cuda'
        with mock.patch.object(faster_whisper, 'WhisperModel', ProbedModel), \
                mock.patch.object(whisper_worker, 'open_nvidia_library') as self.opened:
            return worker, worker.warmup(parallel)

    def loads(self):
        """(way, lanes, models alive before it) of every load."""
        return [load[2:] for load in ProbedModel.loads]

    def test_the_first_way_that_reads_the_phrase_is_taken(self):
        worker, answer = self.warmup(self.RIGHT, parallel=True)
        self.assertEqual((answer['way'], answer['model']), ('int8_float16', 'small'))
        self.assertEqual(self.loads(), [('int8_float16', 2, 0)])
        self.assertEqual(len(ProbedModel.sounds[0]), 84960)
        self.opened.assert_called_once_with(None, True)

    def test_a_wrong_text_leads_to_the_second_way(self):
        # Two models at once might not fit into a card of 4 GB. With one lane the text would be as wrong.
        worker, answer = self.warmup(self.WRONG, self.RIGHT, parallel=True)
        self.assertEqual(answer['way'], 'int8_float32')
        self.assertEqual(self.loads(), [('int8_float16', 2, 0), ('int8_float32', 2, 0)])

    def test_a_way_the_card_does_not_know_leads_to_the_second(self):
        worker, answer = self.warmup(self.UNKNOWN_WAY, self.RIGHT)
        self.assertEqual(answer['way'], 'int8_float32')

    def test_the_way_that_worked_before_is_tried_first(self):
        worker, answer = self.warmup(self.WRONG, self.RIGHT, ways=('int8_float32', 'int8_float16'))
        self.assertEqual((answer['way'], len(self.loads())), ('int8_float32', 1))

    def test_a_text_wrong_both_ways_is_named(self):
        with self.assertRaises(StartError) as caught:
            self.warmup(self.WRONG, self.WRONG, parallel=True)
        self.assertEqual(caught.exception.facts, dict(code='wrong_text', model='small', own=False))
        for way in self.WAYS:
            self.assertIn(f'{way}: WrongText: !!!!', str(caught.exception))
        self.assertEqual(self.loads(), [('int8_float16', 2, 0), ('int8_float32', 2, 0)])

    def test_a_full_card_is_not_asked_for_the_way_that_needs_more(self):
        full = RuntimeError('CUDA failed with error out of memory')
        with self.assertRaises(StartError) as caught:
            self.warmup(full, self.RIGHT, parallel=True)
        self.assertEqual(caught.exception.facts['code'], 'card_memory')
        # One lane instead of two may still fit.
        self.assertEqual([load[:2] for load in self.loads()], [('int8_float16', 2), ('int8_float16', 1)])

    def test_ones_own_folder_still_warms_up_on_silence(self):
        worker, answer = self.warmup(self.WRONG, ways=())
        self.assertNotIn('way', answer)
        self.assertEqual(self.loads(), [('float16', 1, 0)])
        self.assertEqual((len(ProbedModel.sounds[0]), abs(ProbedModel.sounds[0]).max()), (16000, 0))
        self.opened.assert_called_once_with(None, False)

    def test_half_of_the_words_is_enough(self):
        for text, right in ((self.RIGHT, True), ('показывают на пирамидах и разные', True),
                            ('Сцены показывали на пирамиде, и разный пирамиды освещается', True),
                            ('Сцены на пирамидах', False), ('', False), (self.WRONG, False), ('Субтитры сделал и на и на', False)):
            self.assertEqual(reads_right(text), right, text)

    def test_the_phrase_is_speech_of_five_seconds(self):
        sound = probe_phrase()
        self.assertEqual((sound.dtype.str, len(sound)), ('<f4', 84960))
        self.assertTrue(0.1 < abs(sound).max() < 1)


class LibraryTests(unittest.TestCase):
    """The library of NVIDIA is opened before the model. A process with two lanes would wait forever for a missing one."""

    def folder(self, data=None):
        place = tempfile.TemporaryDirectory(prefix='Анна Тест ', ignore_cleanup_errors=True)
        self.addCleanup(place.cleanup)
        if data is not None:
            library = Path(place.name) / 'nvidia' / 'cublas' / 'bin' / 'cublas64_12.dll'
            library.parent.mkdir(parents=True)
            library.write_bytes(data)
        return place.name

    @unittest.skipUnless(sys.platform == 'win32', 'The libraries are those of Windows')
    def test_a_broken_library_is_named_at_once(self):
        for downloaded, code in ((True, 'library_broken'), (False, 'other')):
            with self.subTest(downloaded):
                worker = WhisperInference(self.folder(b'\0' * 100), 'small', None, ('int8_float16',) if downloaded else ())
                started = time.perf_counter()
                with self.assertRaises(StartError) as caught:
                    open_nvidia_library(worker.cuda_lib_dir, downloaded)
                self.assertEqual(caught.exception.facts['code'], code)
                self.assertLess(time.perf_counter() - started, 1)

    @unittest.skipUnless(sys.platform == 'win32', 'The libraries are those of Windows')
    def test_a_missing_library_is_a_broken_download_and_nothing_to_ones_own_folder(self):
        with mock.patch.dict(os.environ, PATH=''):
            with self.assertRaises(StartError) as caught:
                open_nvidia_library(self.folder(), True)
        self.assertEqual(caught.exception.facts['code'], 'library_broken')
        # Another version of the libraries, for another version of the package: it worked before and goes on.
        open_nvidia_library(self.folder(), False)

    @unittest.skipUnless(sys.platform == 'win32', 'The libraries are those of Windows')
    def test_too_little_memory_for_the_library_is_not_a_broken_download(self):
        import ctypes
        # Windows says it in the language of the computer, the number is the same everywhere.
        for number in (8, 14, 1455):
            with mock.patch.object(ctypes, 'WinDLL', side_effect=OSError(22, 'Die Auslagerungsdatei ist zu klein', None, number)):
                with self.assertRaises(StartError) as caught:
                    open_nvidia_library(self.folder(), True)
            self.assertEqual(caught.exception.facts['code'], 'no_memory', number)

    def test_the_process_tells_the_trouble_of_a_phrase_in_one_word_only_with_the_libraries_of_the_app(self):
        import whisper_worker
        request = b'{"command": "transcribe", "samples": 0}\n'
        full = 'CUDA failed with error out of memory'
        for ways, text, facts in ((('int8_float16',), full, {'code': 'card_memory'}),
                                  (('int8_float16',), 'nobody foresaw this', {'code': 'other'}), ((), full, {})):
            told = []

            class Engine:
                def transcribe(self, *arguments):
                    raise RuntimeError(text)

            engine = Engine()
            engine.ways = ways
            with mock.patch.object(sys, 'stdin', types.SimpleNamespace(buffer=io.BytesIO(request))):
                whisper_worker.serve(engine, [None], told.append, None, None)
            self.assertEqual(told, [dict(facts, type='error', message=text)])

    def test_each_of_two_lanes_tells_it_too(self):
        import whisper_worker
        requests = (b'{"command": "warmup", "parallel": true}\n{"command": "transcribe", "lane": 1, "samples": 0}\n'
                    b'{"command": "shutdown"}\n')

        class Engine:
            device = 'cuda'
            model = types.SimpleNamespace(model=types.SimpleNamespace(num_workers=2))

            def warmup(self, parallel):
                return {'type': 'warmup'}

            def second_channel(self):
                return self

            def transcribe(self, *arguments):
                raise RuntimeError('CUDA failed with error out of memory')

        for options, facts in ((['--ways', 'int8_float16'], {'code': 'card_memory'}), ([], {})):
            stdout = io.StringIO()
            with mock.patch.object(sys, 'stdin', types.SimpleNamespace(buffer=io.BytesIO(requests))), \
                    mock.patch.object(sys, 'stdout', stdout), mock.patch.object(sys, 'argv', [str(WORKER), *options]), \
                    mock.patch.object(whisper_worker, 'WhisperInference', return_value=Engine()):
                whisper_worker.main()
            self.assertEqual(json.loads(stdout.getvalue().splitlines()[-1]),
                             dict(facts, type='error', lane=1, message='CUDA failed with error out of memory'))


class StartTests(unittest.TestCase):
    """The real process, started as the app starts it, on a computer without a single Whisper model."""

    def failure(self, *options, python=(), **variables):
        """What the process answers to the first request of the app."""
        with tempfile.TemporaryDirectory(prefix='Анна Тест ') as empty:
            started = subprocess.run([sys.executable, *python, '-X', 'utf8', str(WORKER), '--model', 'auto', *options],
                                     input=b'{"command": "warmup"}\n', capture_output=True, timeout=120,
                                     env=dict(os.environ, HF_HUB_CACHE=empty, **variables))
        messages = [json.loads(line) for line in started.stdout.splitlines()]
        self.assertEqual([message['type'] for message in messages], ['ready', 'error'],
                         started.stderr.decode(errors='replace'))
        return messages[1]

    def test_without_a_model_the_process_says_so(self):
        told = self.failure()
        self.assertEqual((told['code'], told['model'], told['own']), ('no_model', 'small', False), told)

    def test_a_torn_model_in_the_folder_of_the_app_is_named(self):
        with tempfile.TemporaryDirectory(prefix='Анна Тест ') as models:
            (Path(models) / 'small').mkdir()
            (Path(models) / 'small' / 'model.bin').write_bytes(b'junk')
            told = self.failure('--models-dir', models)
        self.assertEqual((told['code'], told['model'], told['own']), ('model_broken', 'small', True), told)

    @unittest.skipUnless(sys.platform == 'win32', 'The libraries are those of Windows')
    def test_the_libraries_of_the_app_are_told_from_ones_own(self):
        with tempfile.TemporaryDirectory(prefix='Анна Тест ') as libraries:
            library = Path(libraries) / 'nvidia' / 'cublas' / 'bin' / 'cublas64_12.dll'
            library.parent.mkdir(parents=True)
            library.write_bytes(b'junk')
            told = self.failure('--cuda-lib-dir', libraries, '--ways', 'int8_float16,int8_float32')
            self.assertEqual(told['code'], 'library_broken', told)
            self.assertEqual(self.failure('--cuda-lib-dir', libraries)['code'], 'other')

    def test_a_missing_package_is_named(self):
        # Without the folder of packages.
        told = self.failure(python=['-S'])
        self.assertEqual((told['code'], told['package']), ('no_package', 'numpy'), told)

    def test_a_library_that_does_not_load_is_told_before_the_search_for_a_model(self):
        # The first phrase used to be the first to need this library: a person would have downloaded a model by then.
        with tempfile.TemporaryDirectory() as packages:
            (Path(packages) / 'onnxruntime').mkdir()
            (Path(packages) / 'onnxruntime' / '__init__.py').write_text(
                "raise ImportError('DLL load failed while importing onnxruntime_pybind11_state')", encoding='utf-8')
            told = self.failure(PYTHONPATH=packages)
        self.assertEqual(told['code'], 'no_library', told)
        self.assertIn('DLL load failed', told['message'])

    def test_too_little_memory_for_the_packages_is_not_a_broken_installation(self):
        # The advice to install the app again would not help.
        for error in ('MemoryError()', "ImportError('DLL load failed while importing _ext: Файл подкачки слишком мал для завершения операции.')"):
            with tempfile.TemporaryDirectory() as packages:
                (Path(packages) / 'onnxruntime').mkdir()
                (Path(packages) / 'onnxruntime' / '__init__.py').write_text(f'raise {error}', encoding='utf-8')
                self.assertEqual(self.failure(PYTHONPATH=packages)['code'], 'no_memory', error)

    def test_a_failure_nobody_foresaw_keeps_a_long_text(self):
        import whisper_worker
        told = []

        class Engine:
            def warmup(self, parallel):
                raise KeyError('x' * 3000)

        with mock.patch.object(sys, 'stdin', types.SimpleNamespace(buffer=io.BytesIO(b'{"command": "warmup"}\n'))):
            whisper_worker.serve(Engine(), [None], told.append, None, None)
        self.assertEqual([(message['type'], message['code'], len(message['message'])) for message in told],
                         [('error', 'other', 2000)])


class Segment:
    def __init__(self, text):
        self.text = text


class Info:
    """What faster-whisper's transcribe tells about the language besides the segments."""

    def __init__(self, language, all_language_probs):
        self.language, self.all_language_probs = language, all_language_probs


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


class RecordingModel(PromptParts):
    """Stands in for the neural network only: the worker's own decisions stay real."""

    def __init__(self, texts, probabilities=()):
        self.texts = texts
        self.calls = []
        self.model = types.SimpleNamespace(is_multilingual=True)
        # Language chances as faster-whisper reports them: (code, probability) pairs, the likeliest first.
        self.probabilities = list(probabilities)
        self.detections = 0
        # How many times the worker asked for the language of a sound on its own, and how.
        self.checks = 0
        self.check_options = None

    def detect_language(self, audio=None, vad_filter=False, **options):
        self.checks += 1
        self.check_options = dict(options, vad_filter=vad_filter)
        return (self.probabilities[0][0] if self.probabilities else 'ru'), 0.0, self.probabilities

    def transcribe(self, audio, **options):
        self.audio = audio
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

    def test_small_on_cuda_skips_timestamp_tokens_and_counts_the_extra_prompt_token(self):
        worker = self.worker([' Текст. '])
        for seconds, hint, expected in [(2, '', 120), (20, 'я' * 400, 220)]:
            worker.transcribe(speech_like(seconds), hint)
            call = worker.model.calls[-1]
            self.assertTrue(call.get('without_timestamps'))
            self.assertEqual(call['max_new_tokens'], expected)

    def test_processor_and_custom_models_keep_their_decoding_mode(self):
        for device, model in [('cpu', 'small'), ('cuda', 'custom')]:
            worker = self.worker([' Текст. '], device=device)
            worker.model_name = model
            worker.transcribe(speech_like(2))
            self.assertFalse(worker.model.calls[0].get('without_timestamps'))
            self.assertEqual(worker.model.calls[0]['max_new_tokens'], 121)

    def test_silence_and_fragments_never_reach_the_model(self):
        worker = self.worker([' Продолжение следует... '])
        self.assertEqual(worker.transcribe(struct.pack('<16000f', *([0.0] * 16000)), '')['text'], '')
        self.assertEqual(worker.transcribe(speech_like(0.2), '')['text'], '')
        self.assertEqual(worker.model.calls, [])

    def test_quiet_speech_is_lifted_before_voice_detection_in_one_call(self):
        import numpy as np
        worker = self.worker([' Слышу. '])
        audio = np.frombuffer(speech_like(), dtype='<f4') * 0.01
        result = worker.transcribe(audio.tobytes())
        self.assertEqual(result['text'], 'Слышу.')
        self.assertEqual(len(worker.model.calls), 1)
        self.assertTrue(worker.model.calls[0]['vad_filter'])
        np.testing.assert_allclose(worker.model.audio, audio * 25, rtol=1e-5)

    def test_gain_respects_peaks_and_leaves_normal_speech_alone(self):
        import numpy as np
        worker = self.worker([' Текст. '])
        voice = np.frombuffer(speech_like(), dtype='<f4')
        worker.transcribe(voice.tobytes())
        np.testing.assert_array_equal(worker.model.audio, voice)
        quiet = voice * 0.01
        quiet[0] = -0.5
        worker.transcribe(quiet.tobytes())
        self.assertLessEqual(np.abs(worker.model.audio).max(), 1)
        self.assertGreater(worker.model.audio[2], quiet[2])

    def test_sparse_faint_clicks_are_not_amplified_into_speech(self):
        import numpy as np
        worker = self.worker([' Текст. '])
        samples = np.arange(3200)
        click = np.exp(-samples / 135) * np.sin(2 * np.pi * 600 * samples / 16000) * 0.0016
        data = np.tile(click, 60).astype('<f4').tobytes()
        self.assertEqual(worker.transcribe(data)['text'], '')
        self.assertEqual(worker.model.calls, [])

    def test_a_very_quiet_phrase_is_heard_with_or_without_other_sound_from_the_computer(self):
        import numpy as np
        rng = np.random.default_rng(3)
        voice = rng.normal(0, 0.00024, 48000).astype('<f4')
        output = rng.normal(0, 0.04, 60000).astype('<f4')
        for playback in (b'', output.tobytes()):
            worker = self.worker([' Слышу. '])
            self.assertEqual(worker.transcribe(voice.tobytes(), playback=playback)['text'], 'Слышу.')
            np.testing.assert_allclose(worker.model.audio, voice * 50, rtol=1e-5)

    def test_what_is_left_of_an_echo_is_not_taken_for_a_quiet_voice(self):
        import numpy as np
        rng = np.random.default_rng(3)
        output = rng.normal(0, 0.04, 60000).astype('<f4')
        # The same loudness as the quiet voice above, but here it is the residue of a louder echo.
        residue = rng.normal(0, 0.00024, 48000).astype('<f4')
        worker = self.worker([' Продолжение разговора. '])
        result = worker.transcribe((0.15 * output[5000:53000] + residue).tobytes(), playback=output.tobytes())
        self.assertEqual(result['text'], '')
        self.assertEqual(worker.model.calls, [])

    def test_fast_turbo_searches_wide_only_in_long_speech_of_ordinary_loudness(self):
        import numpy as np
        for seconds, loudness, beam in [(5, 0.1, 8), (5, 0.0031, 8), (5, 0.0029, 5), (4.9, 0.1, 5)]:
            worker = self.worker([' Текст. '])
            worker.model_name = 'large-v3-turbo-fast'
            audio = np.frombuffer(speech_like(seconds), dtype='<f4') * (loudness / 0.1)
            worker.transcribe(audio.astype('<f4').tobytes())
            call = worker.model.calls[0]
            self.assertEqual((call['beam_size'], call['repetition_penalty']), (beam, 1.05), f'{seconds} s at {loudness}')

    def test_the_loaded_model_is_reported(self):
        self.assertEqual(self.worker([]).warmup()['model'], 'small')

    def test_turbo_checks_a_duplicated_sentence_once_with_full_context_and_the_same_hint(self):
        worker = self.worker([])
        worker.model_name = 'large-v3-turbo-fast'
        model = worker.model
        calls = []

        def decode(audio, **options):
            calls.append((model.short_window, options))
            text = 'Что такое кэш? Что такое кэш!' if model.short_window else 'Что такое кэш?'
            return iter([Segment(text)]), Info('ru', [])

        model.transcribe = decode
        result = worker.transcribe(speech_like(6), 'SSR', 'ru+en')
        self.assertEqual(result['text'], 'Что такое кэш?')
        self.assertEqual([short for short, _ in calls], [True, False])
        self.assertEqual([options['hotwords'] for _, options in calls], ['SSR', 'SSR'])
        self.assertEqual([options['beam_size'] for _, options in calls], [8, 5])
        self.assertEqual([options.get('repetition_penalty', 1.0) for _, options in calls], [1.05, 1.0])
        self.assertEqual([options['without_timestamps'] for _, options in calls], [True, False])
        self.assertEqual([options['max_new_tokens'] for _, options in calls], [235, 236])

    def test_an_actual_repetition_confirmed_by_turbo_is_kept_and_never_retried_twice(self):
        worker = self.worker(['Can you hear me? Can you hear me?'])
        worker.model_name = 'large-v3-turbo-fast'
        result = worker.transcribe(speech_like(3), '', 'en')
        self.assertEqual(result['text'], 'Can you hear me? Can you hear me?')
        self.assertEqual(len(worker.model.calls), 2)

    def test_turbo_checks_a_doubled_single_word_reply_but_not_ordinary_emphasis(self):
        worker = self.worker(['Готово! Готово.'])
        worker.model_name = 'large-v3-turbo-fast'
        worker.transcribe(speech_like())
        self.assertEqual(len(worker.model.calls), 2)
        worker.model.texts = ['Очень, очень хорошо.']
        self.assertEqual(worker.transcribe(speech_like())['text'], 'Очень, очень хорошо.')
        self.assertEqual(len(worker.model.calls), 3)

    def test_turbo_reserves_space_for_the_hint_in_both_modes(self):
        worker = self.worker(['Two sentences. Two sentences.'])
        worker.model_name = 'large-v3-turbo-fast'
        worker.transcribe(speech_like(20), 'я' * 400, 'en')
        self.assertEqual(worker.prompt_tokens('я' * 400), 228)
        self.assertEqual([call['max_new_tokens'] for call in worker.model.calls], [220, 221])

    def test_two_matching_bursts_of_speech_go_straight_to_full_context(self):
        import numpy as np
        voice = np.random.default_rng(42).standard_normal(16000).astype('<f4')
        voice *= np.linspace(0.01, 0.1, len(voice))
        pair = np.concatenate((voice, np.zeros(4000, dtype='<f4'), voice * 0.7))
        worker = self.worker(['Я не знаю. Я не знаю.'])
        worker.model_name = 'large-v3-turbo-fast'
        worker.transcribe(pair.tobytes())
        self.assertEqual(len(worker.model.calls), 1)
        self.assertFalse(worker.model.calls[0]['without_timestamps'])
        worker.transcribe(voice.tobytes())
        self.assertTrue(worker.model.calls[1]['without_timestamps'])

    def test_standard_models_do_not_do_a_second_pass_for_repetitions(self):
        for model in ('large-v3-turbo', 'small', 'custom'):
            worker = self.worker(['Так и есть. Так и есть.'])
            worker.model_name = model
            worker.transcribe(speech_like())
            self.assertEqual(len(worker.model.calls), 1)

    def scripted(self, worker, texts):
        """Makes the model return `texts` one pass after another. Returns the list the passes are recorded in."""
        calls, queue = [], list(texts)

        def decode(audio, **options):
            calls.append(dict(options, short_window=worker.model.short_window))
            return iter([Segment(queue.pop(0))]), Info('ru', [])

        worker.model.transcribe = decode
        return calls

    def test_a_text_cut_at_a_comma_is_decoded_again_with_timestamps(self):
        # Ten seconds of sound and two words that stop at a comma: `small` without timestamps did that.
        worker = self.worker([])
        calls = self.scripted(worker, ['Он сказал,', 'Он сказал, что придёт завтра.'])
        self.assertEqual(worker.transcribe(speech_like(10))['text'], 'Он сказал, что придёт завтра.')
        self.assertEqual([call['without_timestamps'] for call in calls], [True, False])
        # 182 tokens for ten seconds, asked for twice less the start of the request: 4 tokens, then 3.
        self.assertEqual([call['max_new_tokens'] for call in calls], [360, 361])

    def test_the_longer_of_the_two_texts_is_kept(self):
        worker = self.worker([])
        calls = self.scripted(worker, ['Он сказал,', 'Он,'])
        self.assertEqual(worker.transcribe(speech_like(10))['text'], 'Он сказал,')
        self.assertEqual(len(calls), 2)

    def test_a_text_is_short_below_1_4_words_for_a_second_of_sound(self):
        # Five seconds: seven words are speech of that length, six are not.
        for words, passes in (('раз, два, три, четыре, пять, шесть, семь,', 1), ('раз, два, три, четыре, пять, шесть,', 2)):
            worker = self.worker([])
            calls = self.scripted(worker, [words, words])
            self.assertEqual(worker.transcribe(speech_like(5))['text'], words)
            self.assertEqual(len(calls), passes, words)

    def test_a_text_that_ends_a_sentence_is_not_decoded_again(self):
        worker = self.worker([])
        calls = self.scripted(worker, ['Он сказал.'])
        self.assertEqual(worker.transcribe(speech_like(10))['text'], 'Он сказал.')
        self.assertEqual(len(calls), 1)

    def test_a_pass_with_timestamps_is_final(self):
        for device, model in [('cpu', 'small'), ('cuda', 'custom')]:
            worker = self.worker([], device=device)
            worker.model_name = model
            calls = self.scripted(worker, ['Он сказал,'])
            self.assertEqual(worker.transcribe(speech_like(10))['text'], 'Он сказал,')
            self.assertEqual(len(calls), 1, f'{model} on {device}')

    def test_fast_turbo_decodes_a_cut_text_again_with_the_full_window(self):
        worker = self.worker([])
        worker.model_name = 'large-v3-turbo-fast'
        calls = self.scripted(worker, ['Он сказал,', 'Он сказал, что придёт завтра.'])
        self.assertEqual(worker.transcribe(speech_like(10))['text'], 'Он сказал, что придёт завтра.')
        self.assertEqual([(call['short_window'], call['without_timestamps']) for call in calls], [(True, True), (False, False)])

    def test_a_text_that_turbo_checked_for_repeats_is_not_decoded_a_third_time(self):
        # The pass that settled the repeated words was the full one with timestamps: its comma is final.
        worker = self.worker([])
        worker.model_name = 'large-v3-turbo-fast'
        calls = self.scripted(worker, ['Он сказал, он сказал,', 'Он сказал,', 'Он сказал, что придёт завтра.'])
        self.assertEqual(worker.transcribe(speech_like(10))['text'], 'Он сказал,')
        self.assertEqual(len(calls), 2)

    def test_of_two_texts_with_as_many_words_the_first_stays(self):
        worker = self.worker([])
        calls = self.scripted(worker, ['Он сказал,', 'Он говорил.'])
        self.assertEqual(worker.transcribe(speech_like(10))['text'], 'Он сказал,')
        self.assertEqual(len(calls), 2)

    def test_a_second_cut_text_is_not_decoded_a_third_time(self):
        worker = self.worker([])
        calls = self.scripted(worker, ['Он сказал,', 'Он сказал, что придёт,'])
        self.assertEqual(worker.transcribe(speech_like(10))['text'], 'Он сказал, что придёт,')
        self.assertEqual(len(calls), 2)


class LimitTests(unittest.TestCase):
    def worker(self, probabilities=()):
        worker = WhisperInference(None, 'auto')
        worker.model, worker.model_name = RecordingModel([' Текст. '], probabilities), 'small'
        return worker

    def test_one_pass_may_write_32_tokens_and_15_more_for_each_second(self):
        self.assertEqual([allowed_tokens(int(16000 * seconds)) for seconds in (0.5, 1.0, 2.0, 20.0)], [39, 47, 62, 332])

    def test_a_request_starts_with_three_tokens_and_a_hint_adds_its_own(self):
        worker = self.worker()
        self.assertEqual(worker.prompt_tokens('  '), 3)
        # The mark of a hint, a space and three letters, then the three tokens every request starts with.
        self.assertEqual(worker.prompt_tokens(' SSR '), 8)

    def test_after_a_short_start_twice_the_tokens_are_asked_for(self):
        # CTranslate2 ends a pass at half of the request's start and the tokens asked for, counted together.
        # After a start of 3 tokens the model writes 62 tokens only when 121 are asked for. Asked for 62,
        # it stops at 32, and twenty seconds of fast speech lose their last sentences.
        for seconds, asked in ((0.5, 75), (1.0, 91), (2.0, 121)):
            worker = self.worker()
            worker.transcribe(speech_like(seconds), '')
            self.assertEqual(worker.model.calls[0]['max_new_tokens'], asked, seconds)
        # The longer the start, the less is added: a pass writes 62 tokens after 8 when 116 are asked for.
        worker = self.worker()
        worker.transcribe(speech_like(2.0), ' SSR ')
        self.assertEqual(worker.model.calls[0]['max_new_tokens'], 116)

    def test_after_a_long_start_the_tokens_are_asked_for_as_they_are(self):
        # Half of a long start and the tokens asked for is more than those tokens: nothing is added.
        worker = self.worker()
        worker.transcribe(speech_like(2.0), 'я' * 400)
        self.assertEqual(worker.model.calls[0]['max_new_tokens'], 62)

    def test_the_limit_never_leaves_the_window_of_the_model(self):
        # Asked for more than its window of 448 tokens has left, faster-whisper raises an error and the worker
        # stops. Without a hint the request starts with 3 tokens. 400 letters are the longest hint the app
        # accepts: faster-whisper keeps 223 tokens of it, and the request starts with 227.
        for hint, start, asked in (('', 3, 445), ('я' * 400, 227, 221)):
            worker = self.worker()
            worker.transcribe(speech_like(20.0), hint)
            self.assertEqual((worker.prompt_tokens(hint), worker.model.calls[0]['max_new_tokens']), (start, asked))

    def test_both_passes_of_a_mixed_room_carry_the_limit(self):
        worker = self.worker([('uk', 0.7), ('ru', 0.2), ('en', 0.1)])
        worker.transcribe(speech_like(2.0), '', 'ru+en')
        self.assertEqual([call['max_new_tokens'] for call in worker.model.calls], [121, 121])

    def test_the_spare_passes_stay(self):
        worker = self.worker()
        worker.transcribe(speech_like(), '')
        self.assertEqual(worker.model.calls[0]['temperature'], (0.0, 0.2, 0.4))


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


class StockPhraseTests(unittest.TestCase):
    """Texts Whisper writes over melodies and chimes. One stays when the sound is likely to be Russian or English speech."""

    def heard(self, text, room, probabilities):
        worker = WhisperInference(None, 'auto')
        worker.device = 'cuda'
        worker.model, worker.model_name = RecordingModel([f' {text} '], probabilities), 'small'
        return worker.transcribe(speech_like(), '', room)['text'], worker.model

    def test_a_stock_phrase_over_sound_unlike_speech_is_dropped(self):
        for invented in ('Thank you.', 'Thanks.', 'you', 'Bye.', 'Bye-bye.', "We'll be right back.",
                         "We'll see you next time.", 'See you next time.', 'All right.', 'Amen.', 'uh', 'Oh.',
                         'Okay.', "What's up?", "What's", 'Hello, everyone.'):
            text, model = self.heard(invented, 'en', [('en', 0.33), ('cy', 0.3), ('ru', 0.05)])
            self.assertEqual(text, '', invented)
            self.assertEqual(model.checks, 1, invented)
            # The language is asked of the same speech the text came from.
            self.assertIs(model.check_options['vad_filter'], True)

    def test_a_stock_phrase_said_aloud_stays(self):
        self.assertEqual(self.heard('Thank you.', 'en', [('en', 0.8), ('ru', 0.1)])[0], 'Thank you.')
        # The boundary itself is on the side of speech.
        self.assertEqual(self.heard('Thank you.', 'en', [('en', 0.7)])[0], 'Thank you.')
        self.assertEqual(self.heard('Thank you.', 'en', [('en', 0.69)])[0], '')

    def test_russian_and_english_count_together_in_every_room(self):
        # The people who use the app speak both: an accent moves the likelihood from one to the other.
        self.assertEqual(self.heard('Thank you.', 'en', [('en', 0.45), ('ru', 0.3)])[0], 'Thank you.')
        self.assertEqual(self.heard('Okay.', 'en', [('ru', 0.6), ('en', 0.2)])[0], 'Okay.')
        # English said aloud in a Russian room is speech too.
        self.assertEqual(self.heard('Thank you.', 'ru', [('en', 0.9), ('ru', 0.02)])[0], 'Thank you.')
        self.assertEqual(self.heard('Ух!', 'ru', [('ru', 0.8)])[0], 'Ух!')
        # A sound that is neither is no speech in any room.
        for invented in ('ДИНАМИЧНАЯ МУЗЫКА', 'М-м-м', 'Ух!'):
            self.assertEqual(self.heard(invented, 'ru', [('ja', 0.5), ('ru', 0.3)])[0], '', invented)
        self.assertEqual(self.heard('you', 'en', [('cy', 0.6), ('en', 0.05)])[0], '')
        self.assertEqual(self.heard('you', 'ru', [('cy', 0.6), ('en', 0.05)])[0], '')

    def test_a_mixed_room_adds_both_languages_and_checks_nothing_twice(self):
        # The pass that decoded the phrase has already weighed the languages.
        dropped, model = self.heard('Thank you.', 'ru+en', [('en', 0.4), ('ru', 0.2)])
        self.assertEqual((dropped, model.checks), ('', 0))
        kept, model = self.heard('Thank you.', 'ru+en', [('en', 0.5), ('ru', 0.25)])
        self.assertEqual((kept, model.checks), ('Thank you.', 0))

    def test_a_mixed_room_without_language_chances_checks_the_language_itself(self):
        worker = WhisperInference(None, 'auto')
        worker.device = 'cuda'
        worker.model, worker.model_name = RecordingModel([], [('en', 0.3)]), 'small'
        worker.model.transcribe = lambda audio, **options: (iter([Segment(' Thank you. ')]), Info('en', None))
        self.assertEqual(worker.transcribe(speech_like(), '', 'ru+en')['text'], '')
        self.assertEqual(worker.model.checks, 1)

    def test_a_stock_phrase_inside_real_speech_is_never_touched(self):
        for spoken, room in (('Thank you, see you tomorrow.', 'en'), ('Классная музыка играет.', 'ru')):
            text, model = self.heard(spoken, room, [('en', 0.1)])
            self.assertEqual((text, model.checks), (spoken, 0))

    def test_ordinary_text_costs_no_language_check(self):
        text, model = self.heard('Сделали SSR.', 'ru', [('ru', 0.1)])
        self.assertEqual((text, model.checks), ('Сделали SSR.', 0))


class FakeNetwork:
    """The CTranslate2 network inside faster-whisper: language chances for one encoded window."""
    is_multilingual = True

    def __init__(self, chances):
        self.chances = chances

    def detect_language(self, encoded):
        return [[(f'<|{code}|>', chance) for code, chance in self.chances]]


class FakeWhisperModel(PromptParts):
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

    def test_two_channels_share_the_network_but_not_language_or_short_window_state(self):
        worker = self.worker([('ru', 0.9)])
        other = worker.second_channel()
        self.assertIs(other.model.model, worker.model.model)
        other.model.short_window = True
        other.model._first_window = ('other', 'audio')
        self.assertFalse(worker.model.short_window)
        self.assertIsNone(worker.model._first_window)

    def test_turbo_uses_the_same_short_window_for_language_and_text_and_never_trims_speech(self):
        import numpy as np
        worker = self.worker([('ru', 0.9)])
        worker.device = 'cuda'
        worker.model_name = 'large-v3-turbo-fast'
        worker.transcribe(speech_like(2), '', 'ru+en')
        self.assertEqual(len(worker.model.encoded), 1)
        self.assertEqual(worker.model.encoded[0].shape[-1], 1400)
        features = np.zeros((128, 3000), dtype='f4')
        features[-1, 2680] = 0.4
        worker.model.short_window = True
        worker.model.encode(features)
        np.testing.assert_array_equal(worker.model.encoded[-1][:, :2681], features[:, :2681])
        worker.decode(np.frombuffer(speech_like(2), dtype='<f4'), '', 'ru+en', False)
        self.assertEqual(len(worker.model.encoded), 3)
        self.assertEqual(worker.model.encoded[-1].shape[-1], 3000)

    def test_when_vad_removes_all_audio_there_is_no_language_to_detect(self):
        import numpy as np
        worker = self.worker([('en', 0.9), ('ru', 0.1)])
        # Empty audio still has the feature extractor's final padding frame.
        worker.model.detect_language(features=np.zeros((80, 1), dtype=np.float32))
        self.assertEqual(worker.model.encoded, [])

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


REAL_SPEECH = os.environ.get('WWT_TEST_SPEECH_F32')
FAST_SPEECH = os.environ.get('WWT_TEST_FAST_SPEECH_F32')
# Letters and commas the tokenizer cannot merge: this hint alone fills its half of the model's window.
LONGEST_HINT = 'ё, ' * 133


class CountingNetwork:
    """The CTranslate2 network of a loaded model, counting the tokens every pass writes."""

    def __init__(self, network):
        self.network, self.written = network, []

    def __getattr__(self, name):
        return getattr(self.network, name)

    def generate(self, features, prompts, **options):
        result = self.network.generate(features, prompts, **options)
        self.written.append(len(result[0].sequences_ids[0]))
        return result


@unittest.skipUnless(REAL_SPEECH, 'Runs the real Whisper model. Needs WWT_TEST_SPEECH_F32 (16 kHz mono f32le). '
                                  'WWT_TEST_CUDA names the NVIDIA libraries, WWT_TEST_MODEL the model.')
class RealModelTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.worker = WhisperInference(os.environ.get('WWT_TEST_CUDA') or None, os.environ.get('WWT_TEST_MODEL') or 'auto')
        cls.worker.warmup()
        cls.speech = Path(REAL_SPEECH).read_bytes()
        # The first phrase after loading takes longer than the rest.
        cls.worker.transcribe(cls.speech[64000:4 * 64000], '', 'ru')

    def looping(self, phrase, hint='', limited=True):
        """Decodes `phrase` with the end-of-text token forbidden: no recording makes the model loop on demand,
        and this way it writes until something stops it, as it does in a real loop. Returns the tokens every
        pass wrote and the seconds the phrase took.
        On Windows with CUDA use CTranslate2 4.7.2 or newer. Version 4.7.1 can crash during cleanup
        after printing the test results (OpenNMT/CTranslate2#1912)."""
        model = self.worker.model
        end_of_text = model.hf_tokenizer.token_to_id('<|endoftext|>')
        real, network = model.transcribe, model.model
        counting = model.model = CountingNetwork(network)

        def transcribe(audio, **options):
            if not limited:
                options['max_new_tokens'] = None
            return real(audio, suppress_tokens=[-1, end_of_text], **options)

        model.transcribe = transcribe
        try:
            started = time.perf_counter()
            self.worker.transcribe(phrase, hint, 'ru')
            return counting.written, time.perf_counter() - started
        finally:
            del model.transcribe
            model.model = network

    def test_a_decoding_loop_stops_where_the_limit_says(self):
        phrase = self.speech[64000:4 * 64000]
        allowed = allowed_tokens(len(phrase) // 4)
        written, limited = self.looping(phrase)
        free, unlimited = self.looping(phrase, limited=False)
        print(f'never-ending phrase of {len(phrase) / 64000:.1f} s: {limited:.2f} s, passes of {written} tokens with '
              f'the limit; {unlimited:.2f} s, passes of {free} tokens without')
        # Every pass writes what the limit allows: not half of it, and not as much as the model writes on its own.
        self.assertEqual(set(written), {allowed})
        self.assertGreater(min(free), 2 * allowed)
        self.assertLess(limited, unlimited)
        # After a hint a pass may write one token more, whatever the length of the hint.
        for hint in ('SSR, метатеги, спринт', LONGEST_HINT):
            written, _ = self.looping(phrase, hint)
            self.assertLessEqual(set(written), {allowed, allowed + 1}, hint[:12])

    def test_the_longest_hint_and_the_longest_phrase_fit_the_window(self):
        extra_token = int(self.worker.device == 'cuda' and self.worker.model_name in ('small', 'large-v3-turbo-fast'))
        self.assertEqual(self.worker.prompt_tokens(LONGEST_HINT), 227 + extra_token)
        phrase = (self.speech * (20 * 64000 // len(self.speech) + 1))[:20 * 64000]
        self.assertIsInstance(self.worker.transcribe(phrase, LONGEST_HINT, 'ru')['text'], str)

    @unittest.skipUnless(FAST_SPEECH, 'Needs WWT_TEST_FAST_SPEECH_F32: about 20 s of fast speech in Russian without '
                                      'pauses (16 kHz mono f32le).')
    def test_the_limit_leaves_long_fast_speech_whole(self):
        # Twenty seconds of speech twice as fast as usual take about 170 tokens. A limit that works as half of
        # itself cut the last sentences of such a phrase.
        phrase = Path(FAST_SPEECH).read_bytes()[:20 * 64000]
        model = self.worker.model
        limited = self.worker.transcribe(phrase, '', 'ru')['text']
        real = model.transcribe

        def unlimited(audio, **options):
            options['max_new_tokens'] = None
            return real(audio, **options)

        model.transcribe = unlimited
        try:
            free = self.worker.transcribe(phrase, '', 'ru')['text']
        finally:
            del model.transcribe
        self.assertGreater(len(free), 300, 'The recording must hold a lot of speech')
        self.assertEqual(limited, free)


if __name__ == '__main__':
    unittest.main()
