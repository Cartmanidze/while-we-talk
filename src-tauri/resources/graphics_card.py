"""What the app asks about a graphics card of NVIDIA apart from recognition itself: which one is in this computer, and
the unpacking of the libraries the app has downloaded. A run answers with one line of JSON and ends, so that the card
of a laptop may go to sleep again."""
import base64
import csv
import ctypes
import errno
import hashlib
import io
import json
from pathlib import Path
import sys
import zipfile
import zlib

LIBRARIES = ('nvidia/cublas/bin/cublas64_12.dll', 'nvidia/cublas/bin/cublasLt64_12.dll')
# How a torn package shows itself: zipfile looks at its own marks and sums before anybody comes to those of NVIDIA.
TORN = (zipfile.BadZipFile, zlib.error, KeyError, StopIteration, NotImplementedError)
# What the driver calls the two halves of Compute Capability, such as 7 and 5 of a GTX 1650.
MAJOR, MINOR = 75, 76


class Refused(Exception):
    """The driver does not tell."""


def open_driver():
    return ctypes.WinDLL('nvcuda.dll')


def card():
    try:
        return describe(open_driver())
    except (OSError, AttributeError) as error:
        return {'type': 'no_card', 'message': f'{type(error).__name__}: {error}'}


def describe(driver):
    """The first card: recognition takes that one."""
    def ask(name, *arguments):
        code = getattr(driver, name)(*arguments)
        if code:
            raise Refused(f'{name}: {code}')

    def number(name, *arguments, kind=ctypes.c_int):
        value = kind()
        ask(name, ctypes.byref(value), *arguments)
        return value.value

    try:
        ask('cuInit', 0)
        if not number('cuDeviceGetCount'):
            raise Refused('no cards')
        device = ctypes.c_int(number('cuDeviceGet', 0))
        name = ctypes.create_string_buffer(256)
        ask('cuDeviceGetName', name, len(name), device)
        return {'type': 'card', 'name': name.value.decode('utf-8', 'replace'),
                'memory': number('cuDeviceTotalMem_v2', device, kind=ctypes.c_size_t),
                'capability': 10 * number('cuDeviceGetAttribute', MAJOR, device) + number('cuDeviceGetAttribute', MINOR, device),
                'cuda': number('cuDriverGetVersion')}
    except Refused as error:
        return {'type': 'no_card', 'message': str(error)}


def copy_checked(source, target, wanted):
    """Writes a file piece by piece. False, and no file, when it is not what its sum says."""
    total = hashlib.sha256()
    with open(target, 'wb') as out:
        while piece := source.read(1 << 20):
            total.update(piece)
            out.write(piece)
    if base64.urlsafe_b64encode(total.digest()).decode().rstrip('=') == wanted:
        return True
    target.unlink()
    return False


def unpack(archive, folder):
    """Two libraries and the licence out of the package of NVIDIA, each with the sum its list (RECORD) gives."""
    try:
        with zipfile.ZipFile(archive) as package:
            named = lambda end: next(name for name in package.namelist() if name.endswith(end))
            rows = csv.reader(io.StringIO(package.read(named('.dist-info/RECORD')).decode('utf-8')))
            sums = {name: value.removeprefix('sha256=') for name, value, _ in rows}
            for name, place in [*zip(LIBRARIES, LIBRARIES), (named('/License.txt'), 'License.txt')]:
                target = Path(folder) / place
                target.parent.mkdir(parents=True, exist_ok=True)
                with package.open(name) as inside:
                    if not copy_checked(inside, target, sums.get(name)):
                        return {'type': 'error', 'code': 'wrong_sum', 'message': name}
        return {'type': 'unpacked'}
    except Exception as error:
        full = isinstance(error, OSError) and error.errno == errno.ENOSPC
        code = 'wrong_sum' if isinstance(error, TORN) else 'no_space' if full else 'other'
        return {'type': 'error', 'code': code, 'message': f'{type(error).__name__}: {error}'}


def main():
    what, *arguments = sys.argv[1:]
    print(json.dumps(card() if what == 'card' else unpack(*arguments), ensure_ascii=False))


if __name__ == '__main__':
    main()
