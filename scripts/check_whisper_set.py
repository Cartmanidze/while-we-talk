"""Checks the Python that goes into the installer. prepare-whisper.ps1 starts this file with that very Python, in
an empty environment: check_whisper_set.py <whisper_worker.py> <an empty folder>.

The worker looks for a model last. So on a computer without a model the right answer is "no model": it means that
every package and every library has loaded. Each library must come from the set or be a part of Windows.
"""
import ctypes
import os
import re
import sys
from ctypes import wintypes
from pathlib import Path

# The Microsoft C++ runtime. Windows does not include it; a copy some other program left in System32 may be too old.
# Three digits: msvcp60.dll is an old part of Windows itself.
RUNTIME = re.compile(r'(msvcp|vcruntime|concrt|vcomp)\d{3}(_\d+)?\.dll', re.I)


def loaded_libraries():
    """The paths of all libraries of this process."""
    kernel, psapi = ctypes.WinDLL('kernel32'), ctypes.WinDLL('psapi')
    kernel.GetCurrentProcess.restype = wintypes.HANDLE
    process = wintypes.HANDLE(kernel.GetCurrentProcess())
    modules, needed = (wintypes.HMODULE * 2048)(), wintypes.DWORD()
    if not psapi.EnumProcessModulesEx(process, modules, ctypes.sizeof(modules), ctypes.byref(needed), 3):
        raise ctypes.WinError()
    paths = []
    for module in modules[:needed.value // ctypes.sizeof(wintypes.HMODULE)]:
        name = ctypes.create_unicode_buffer(1024)
        psapi.GetModuleFileNameExW(process, wintypes.HMODULE(module), name, len(name))
        paths.append(name.value)
    return paths


def inside(path, folder):
    return os.path.normcase(os.path.abspath(path)).startswith(os.path.normcase(os.path.abspath(folder)) + os.sep)


def troubles(worker, models):
    """What is wrong with the set, one line for each thing."""
    sys.path.insert(0, str(Path(worker).parent))
    from whisper_worker import StartError, WhisperInference
    try:
        WhisperInference(None, 'small', models).warmup()
        yield 'A model was found where there must be none: the check is not run in an empty environment.'
    except StartError as error:
        if error.facts['code'] != 'no_model':
            yield f"The worker does not start: {error.facts['code']}: {error}"
    root, windows = Path(sys.executable).parent, os.environ['SystemRoot']
    drive = os.path.splitdrive(windows)[0]
    # The antivirus of Windows looks into every process, and it lives outside the folder of Windows.
    of_windows = windows, drive + r'\Program Files\Windows Defender', drive + r'\ProgramData\Microsoft\Windows Defender'
    libraries = loaded_libraries()
    for path in libraries:
        if inside(path, root):
            continue
        if not any(inside(path, folder) for folder in of_windows):
            yield f'A library from outside: {path}'
        elif RUNTIME.fullmatch(Path(path).name):
            yield f'The Microsoft library must come with the set: {path}'
    print(f'{sum(inside(path, root) for path in libraries)} libraries from the set, '
          f'{sum(any(inside(path, folder) for folder in of_windows) for path in libraries)} from Windows')


if __name__ == '__main__':
    found = list(troubles(sys.argv[1], sys.argv[2]))
    print('\n'.join(found) or 'The set is complete.')
    sys.exit(1 if found else 0)
