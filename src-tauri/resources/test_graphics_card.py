import base64
import errno
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
import zipfile

import graphics_card
from graphics_card import describe, unpack

BIN = 'nvidia/cublas/bin/'
LICENCE = 'nvidia_cublas_cu12-12.9.2.10.dist-info/licenses/License.txt'
RECORD = 'nvidia_cublas_cu12-12.9.2.10.dist-info/RECORD'
FILES = {BIN + 'cublas64_12.dll': b'small' * 300_000, BIN + 'cublasLt64_12.dll': b'large' * 500_000,
         BIN + 'nvblas64_12.dll': b'nobody needs it', LICENCE: b'the words of NVIDIA'}


class Driver:
    """The functions of nvcuda.dll that are asked. The cards: (name, memory, major, minor)."""

    def __init__(self, cards, answer=0, version=12020):
        self.cards, self.answer, self.version = cards, answer, version

    def cuInit(self, flags):
        return self.answer

    def cuDriverGetVersion(self, version):
        version._obj.value = self.version
        return 0

    def cuDeviceGetCount(self, count):
        count._obj.value = len(self.cards)
        return 0

    def cuDeviceGet(self, device, index):
        device._obj.value = index
        return 0

    def cuDeviceGetName(self, name, length, device):
        name.value = self.cards[device.value][0].encode()
        return 0

    def cuDeviceTotalMem_v2(self, memory, device):
        memory._obj.value = self.cards[device.value][1]
        return 0

    def cuDeviceGetAttribute(self, value, attribute, device):
        value._obj.value = self.cards[device.value][{75: 2, 76: 3}[attribute]]
        return 0


def archive(folder, files=FILES, record=None):
    """A package like that of NVIDIA. `record`: the files its list of sums speaks about."""
    path = Path(folder) / 'package.whl'
    with zipfile.ZipFile(path, 'w', zipfile.ZIP_DEFLATED) as package:
        for name, data in files.items():
            package.writestr(name, data)
        lines = [f'{name},sha256={base64.urlsafe_b64encode(hashlib.sha256(data).digest()).decode().rstrip("=")},{len(data)}'
                 for name, data in (record or files).items()]
        package.writestr(RECORD, '\n'.join([*lines, f'{RECORD},,', '']))
    return path


def files_in(folder):
    return {path.relative_to(folder).as_posix(): path.read_bytes() for path in Path(folder).rglob('*') if path.is_file()}


class WhichCard(unittest.TestCase):
    def test_the_first_card_is_described(self):
        driver = Driver([('NVIDIA GeForce GTX 1650', 4_294_770_688, 7, 5), ('NVIDIA GeForce RTX 4090', 25_756_696_576, 8, 9)])
        self.assertEqual(describe(driver), {'type': 'card', 'name': 'NVIDIA GeForce GTX 1650', 'memory': 4_294_770_688,
                                            'capability': 75, 'cuda': 12020})
        self.assertEqual(describe(Driver([('NVIDIA GeForce RTX 5060', 8_546_484_224, 12, 0)]))['capability'], 120)

    def test_without_a_driver_or_a_card_there_is_none(self):
        self.assertEqual(describe(Driver([], answer=100)), {'type': 'no_card', 'message': 'cuInit: 100'})
        self.assertEqual(describe(Driver([]))['type'], 'no_card')
        with mock.patch.object(graphics_card, 'open_driver', side_effect=FileNotFoundError('nvcuda.dll')):
            answer = graphics_card.card()
        self.assertEqual(answer, {'type': 'no_card', 'message': 'FileNotFoundError: nvcuda.dll'})

    def test_a_driver_that_refuses_to_tell_has_no_card(self):
        driver = Driver([('NVIDIA GeForce GTX 1650', 4_294_770_688, 7, 5)])
        driver.cuDeviceTotalMem_v2 = lambda memory, device: 201
        self.assertEqual(describe(driver), {'type': 'no_card', 'message': 'cuDeviceTotalMem_v2: 201'})


class Unpacking(unittest.TestCase):
    def setUp(self):
        place = tempfile.TemporaryDirectory()
        self.addCleanup(place.cleanup)
        self.place = Path(place.name)
        # The folder of a user: Russian letters and a space.
        self.folder = self.place / 'Анна Тест' / 'nvidia.part'

    def test_the_two_libraries_and_the_licence_come_out(self):
        self.assertEqual(unpack(archive(self.place), self.folder), {'type': 'unpacked'})
        self.assertEqual(files_in(self.folder), {
            BIN + 'cublas64_12.dll': FILES[BIN + 'cublas64_12.dll'],
            BIN + 'cublasLt64_12.dll': FILES[BIN + 'cublasLt64_12.dll'],
            'License.txt': b'the words of NVIDIA'})

    def test_a_file_unlike_its_sum_is_refused(self):
        for name in (BIN + 'cublas64_12.dll', BIN + 'cublasLt64_12.dll', LICENCE):
            with self.subTest(name):
                package = archive(self.place, record={**FILES, name: b'what NVIDIA wrote'})
                answer = unpack(package, self.folder)
                self.assertEqual((answer['type'], answer['code']), ('error', 'wrong_sum'))
                self.assertIn(name, answer['message'])
                self.assertNotIn(FILES[name], files_in(self.folder).values())

    def test_a_file_without_a_sum_is_refused(self):
        record = {name: data for name, data in FILES.items() if not name.endswith('cublas64_12.dll')}
        answer = unpack(archive(self.place, record=record), self.folder)
        self.assertEqual((answer['type'], answer['code']), ('error', 'wrong_sum'))

    def test_unpacking_starts_over_what_was_cut_short(self):
        begun = self.folder / BIN / 'cublasLt64_12.dll'
        begun.parent.mkdir(parents=True)
        begun.write_bytes(b'x' * 9_000_000)
        self.assertEqual(unpack(archive(self.place), self.folder), {'type': 'unpacked'})
        self.assertEqual(begun.read_bytes(), FILES[BIN + 'cublasLt64_12.dll'])

    def test_a_full_disk_has_its_word(self):
        with mock.patch.object(graphics_card, 'copy_checked', side_effect=OSError(errno.ENOSPC, 'No space left on device')):
            self.assertEqual(unpack(archive(self.place), self.folder)['code'], 'no_space')
        with mock.patch.object(graphics_card, 'copy_checked', side_effect=PermissionError(errno.EACCES, 'Permission denied')):
            self.assertEqual(unpack(archive(self.place), self.folder)['code'], 'other')

    def test_a_torn_package_is_no_better_than_a_wrong_sum(self):
        """Otherwise every new try would unpack the same file: the app takes away and downloads anew what has a wrong sum."""
        good, broken = archive(self.place).read_bytes(), self.place / 'broken.whl'
        library, name = good.index(b'cublas64_12.dll') + len('cublas64_12.dll'), good.rindex(b'cublas64_12.dll')
        changed = lambda at, to: good[:at] + to + good[at + len(to):]
        for words, damage, error in (
                ('no archive at all', b'not an archive', 'BadZipFile'),
                ('the end has not reached the disk', changed(len(good) - 200, bytes(200)), 'BadZipFile'),
                ('a library is damaged at its beginning', changed(library, bytes(8)), 'Error -3 while decompressing'),
                ('a library is damaged in the middle', changed(library + 100, b'\xff' * 64), 'Bad CRC-32'),
                ('the name of a library is damaged', changed(name, b'x'), 'KeyError'),
                ('the marks of a library are damaged', changed(name - len(BIN) - 40, b'\xff'), 'NotImplementedError'),
                ('the list of sums is damaged', good.replace(b'RECORD', b'xxxxxx'), 'StopIteration')):
            with self.subTest(words):
                broken.write_bytes(damage)
                answer = unpack(broken, self.folder)
                self.assertIn(error, answer['message'])
                self.assertEqual((answer['type'], answer['code']), ('error', 'wrong_sum'))


class ShortRun(unittest.TestCase):
    """As the app starts it: one line of JSON, and the process ends well whatever it has to say."""

    def run_it(self, *arguments):
        done = subprocess.run([sys.executable, '-X', 'utf8', graphics_card.__file__, *map(str, arguments)],
                              capture_output=True, timeout=60)
        self.assertEqual((done.returncode, done.stderr), (0, b''))
        return json.loads(done.stdout.decode('utf-8'))

    def test_the_answer_is_one_line(self):
        self.assertIn(self.run_it('card')['type'], ('card', 'no_card'))
        with tempfile.TemporaryDirectory() as place:
            folder = Path(place) / 'Анна Тест'
            self.assertEqual(self.run_it('unpack', archive(place), folder), {'type': 'unpacked'})
            self.assertEqual(len(files_in(folder)), 3)
            self.assertEqual(self.run_it('unpack', Path(place) / 'нет такого.whl', folder)['code'], 'other')


if __name__ == '__main__':
    unittest.main()
