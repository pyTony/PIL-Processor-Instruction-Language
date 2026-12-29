#!/usr/bin/env python3
"""Compile DOS COM/MZ, static Linux i386 ELF32 or Win32 x86 PE32 with shared Dine.

Unlike the byte-loader launcher, this emits an application address dispatcher
and native-form arguments ahead of time. ELF32 and PE32 select PIL lowering automatically.
Executable resources remain data; code loaded or modified later uses the shared
reference path. Inspect measured coverage before claiming complete native code.
"""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
_startup_spec = importlib.util.spec_from_file_location("pil_runtime_startup", Path(__file__).with_name("runtime_startup.py"))
runtime_startup = importlib.util.module_from_spec(_startup_spec)
_startup_spec.loader.exec_module(runtime_startup)


def run(command):
    subprocess.run([str(arg) for arg in command], cwd=ROOT, check=True)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('input', type=Path)
    parser.add_argument('--output-dir', type=Path, default=ROOT / 'programs' / 'compiled')
    parser.add_argument('--engine', type=Path, help='existing application compiler executable')
    parser.add_argument('--runtime', type=Path, help='existing shared Dine library (defaults to PIL_RUNTIME env var or target/release)')
    parser.add_argument('--pil', action='store_true',
                        help='emit whole-block PIL-lowered Rust (opt-level=3) instead of PILAPP02 metadata')
    parser.add_argument('-f', '--force', action='store_true',
                        help='overwrite existing native application output (and update copied runtime if needed)')
    parser.add_argument('--no-copy-runtime', action='store_true',
                        help='do not copy the shared Dine library into the output directory (resolve it via PATH / system library path)')
    args = parser.parse_args(argv)
    source = args.input.resolve(strict=True)
    if not source.is_file():
        parser.error('input must be a file')
    target = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')).resolve()
    binary_suffix = '.exe' if os.name == 'nt' else ''
    library_name = 'dine.dll' if os.name == 'nt' else 'libdine.dylib' if sys.platform == 'darwin' else 'libdine.so'
    env_runtime = os.environ.get('PIL_RUNTIME', '').strip()
    runtime_arg = args.runtime
    if runtime_arg is None and env_runtime:
        candidate = Path(env_runtime)
        runtime_arg = candidate / library_name if candidate.is_dir() else candidate
    no_copy_runtime = args.no_copy_runtime or os.environ.get('PIL_NO_COPY_RUNTIME', '').strip() == '1'
    engine = args.engine.resolve(strict=True) if args.engine else target / 'release' / ('pil' + binary_suffix)
    runtime = runtime_arg.resolve(strict=True) if runtime_arg else target / 'release' / library_name
    if runtime.name != library_name:
        parser.error('runtime must retain its standard shared-library filename')
    output = args.output_dir.resolve()
    executable = output / ('Native_' + source.stem + binary_suffix)
    metadata = executable.with_suffix('.native.json')
    if not args.force and (executable.exists() or metadata.exists()):
        parser.error('native application output already exists; pass --force or choose a new output directory')
    destination = output / runtime.name
    if not no_copy_runtime and not args.force and destination.exists() and runtime.exists() and destination.resolve() != runtime.resolve() and hashlib.sha256(destination.read_bytes()).digest() != hashlib.sha256(runtime.read_bytes()).digest():
        parser.error('output directory contains a different shared runtime; pass --force, --no-copy-runtime, or choose a new output directory')
    if args.engine is None or runtime_arg is None:
        forms_model = runtime_startup.read_forms_model(ROOT)
    if args.engine is None:
        run(['cargo', 'build', '--release', '--locked', '--bin', 'pil',
             *runtime_startup.cargo_features('cli', forms_model)])
    if runtime_arg is None:
        run(['cargo', 'build', '--release', '--locked', '--lib',
             *runtime_startup.cargo_features('library', forms_model)])
    raw = source.read_bytes()
    identity = hashlib.sha256(raw).hexdigest()
    is_elf = raw[:4] == b'\x7fELF'
    is_pe = (
        len(raw) >= 0x40
        and raw[:2] == b'MZ'
        and int.from_bytes(raw[0x3c:0x40], 'little') >= 0x40
        and raw[int.from_bytes(raw[0x3c:0x40], 'little'):int.from_bytes(raw[0x3c:0x40], 'little') + 4] == b'PE\0\0'
    )
    use_pil = args.pil or is_elf or is_pe
    build = target / 'native-applications' / (source.stem + '-' + identity[:16])
    build.mkdir(parents=True, exist_ok=True)
    rust_source = build / 'application.rs'
    prepared = rust_source.with_suffix('.pilapp')
    # Only disposable compiler output under this exact build directory is replaced.
    for path in (rust_source, prepared, rust_source.with_suffix('.pilmap'), rust_source.with_suffix('.pilimg')):
        if path.exists():
            path.unlink()
    emit_flag = '--emit-native-pil' if use_pil else '--emit-native-application'
    run([engine, emit_flag, source, rust_source])
    output.mkdir(parents=True, exist_ok=True)
    staged_executable = build / ('application' + binary_suffix)
    opt_level = '3' if use_pil else 's'
    command = ['rustc', '--edition=2021', '--crate-name', 'native_application',
               '-C', f'opt-level={opt_level}', '-C', 'strip=symbols', '-C', 'panic=abort',
               '-C', 'lto=fat', '-C', 'codegen-units=1',
               '-L', 'native=' + str(runtime.parent),
               rust_source, '-o', staged_executable]
    if os.name != 'nt':
        command += ['-C', 'link-arg=-Wl,-rpath,@loader_path' if sys.platform == 'darwin'
                    else 'link-arg=-Wl,-rpath,$ORIGIN']
    run(command)
    if not no_copy_runtime:
        if destination.resolve() != runtime.resolve():
            if not destination.exists() or args.force:
                shutil.copy2(runtime, destination)
    elif destination.exists() and destination.resolve() != runtime.resolve():
        if hashlib.sha256(destination.read_bytes()).digest() != hashlib.sha256(runtime.read_bytes()).digest():
            print(f'warning: {destination} is a different version of {runtime.name} and may shadow PATH at runtime',
                  file=sys.stderr)
    shutil.copy2(staged_executable, executable)
    record = {
        'format': 2 if use_pil else 1,
        'guest_format': 'linux-elf32' if is_elf else 'win32-pe32' if is_pe else 'dos',
        'input_name': source.name,
        'input_sha256': identity,
        'application': executable.name,
        'shared_runtime': runtime.name,
        'startup_relocation': 'static virtual mapping' if (is_elf or is_pe) else 'completed during compilation',
        'application_dispatch': ('PIL-lowered Rust basic blocks calling OS-agnostic pil_run_application_v1'
                                 if use_pil else 'native address dispatch to shared native CPU forms'),
        'original_file_required_at_runtime': False,
        'retained_executable_resources': True,
        'original_input_bytes_retained_as_resources': True,
        'modified_or_generated_code': ('shared block engine or interpreter; compiled blocks resume when code bytes match again'
                                       if use_pil else 'separate shared interpreter path'),
        'complete_native_coverage': 'must be measured; not asserted by this build',
    }
    metadata.write_text(json.dumps(record, indent=2) + '\n', encoding='utf-8')
    print(executable)
    return 0


if __name__ == '__main__':
    try:
        raise SystemExit(main())
    except (OSError, subprocess.CalledProcessError) as error:
        print(error, file=sys.stderr)
        raise SystemExit(1)
