"""Exercise the exported source and native package using disposable guest inputs."""
from pathlib import Path
import json
import subprocess
import tempfile
import zipfile


def verify_runtime(exe, destination, script, env):
    """Drive the shipped entry points with temporary, external inputs."""
    def run(*args, commands=''):
        return subprocess.run(args, cwd=destination, env=env, input=commands, text=True,
                              capture_output=True, check=True, timeout=180).stdout

    help_text = run(exe, '--help')
    for flag in ('--bench', '--selftest', '--write-loop', '--write-dos-hello', '--verify-backends',
                 '--boot-probe', '--dos-probe', '--run-rom', '--emit-rust',
                 '--stop-log', '--profile', '--ignore-unassigned-out'):
        if flag in help_text or subprocess.run([exe, flag], cwd=destination, env=env,
                                               capture_output=True).returncode == 0:
            raise SystemExit(f'development command leaked: {flag}')
    with tempfile.TemporaryDirectory() as temp:
        raw = Path(temp)/'debug input.bin'
        raw.write_bytes(bytes.fromhex('b0 41 e6 e9 f4'))
        output = run(*script, str(raw), commands='break 0x102\nrun\nstep\nserial tx\nquit\n')
        if 'breakpoint before EIP=00000102' not in output or 'TX: 41' not in output:
            raise SystemExit('runtime debugger transcript failed:\n'+output)
        def service(*args, commands):
            return [json.loads(line) for line in run(exe, '--debug-service', *args,
                                                     commands=commands).splitlines()]
        ready, demo, bye = service(commands='demo hello\nquit\n')
        if not ready['ok'] or demo['ok'] or not bye['quit']:
            raise SystemExit('unexpected empty debugger state or built-in demo')
        _, step, stop = service('--load', raw, commands='step\nrun\n')
        if step['state']['eip'] != 0x102 or stop['guest_output'] != [65] or stop['status'] != 'halt':
            raise SystemExit('raw debugger service failed')
        # Original DOS print-and-exit fixture, with and without an MZ header.
        com, mz = Path(temp)/'output.com', Path(temp)/'output.exe'
        code = bytes.fromhex('ba 0c 01 b4 09 cd 21 b8 00 4c cd 21') + b'OK\r\n$'
        com.write_bytes(code)
        # Even old profiles with own_programs=D may mount D without installing
        # files from a neighboring development tree or altering existing data.
        drive = Path(temp)/'drive'
        drive.mkdir()
        sources = Path(temp)/'programs/dos'
        sources.mkdir(parents=True)
        (sources/'DEMO.COM').write_bytes(code)
        profile = Path(temp)/'guest.conf'
        profile.write_text('program=output.com\nD=drive\nown_programs=D\n', encoding='utf-8')
        if run(exe, '--dos-text', '--plain', '--config', profile).strip() != 'OK' or list(drive.iterdir()):
            raise SystemExit('runtime startup modified the mounted drive or failed to run the profile')
        header = bytearray(32)
        header[:2] = b'MZ'
        for offset, value in [(2, 32+len(code)), (4, 1), (8, 2), (12, 65535), (16, 65534), (24, 28)]:
            header[offset:offset+2] = value.to_bytes(2, 'little')
        mz.write_bytes(header+code)
        _, step, stop = service('--dos', com, commands='step\nrun\n')
        if not step['ok'] or stop['status'] != 'halt' or stop['guest_output'] != list(b'OK\r\n'):
            raise SystemExit(f'DOS COM debugging failed: {stop["status"]}, {stop["text"]}')
        _, step, stop = service('--dos', mz, commands='step\nrun\n')
        if not step['ok'] or stop['status'] != 'halt' or stop['guest_output'] != list(b'OK\r\n'):
            raise SystemExit(f'DOS MZ debugging failed: {stop["status"]}, {stop["text"]}')
        archive = Path(temp)/'dos.zip'
        with zipfile.ZipFile(archive,'w',zipfile.ZIP_DEFLATED) as z:
            z.write(com,'BIN/OUTPUT.COM')
            z.write(mz,'BIN/OUTPUT.EXE')
        utility = exe.with_name('pil-files'+exe.suffix)
        listed = run(utility, '--dos-list', archive)
        _, step, stop = service('--dos', f'{archive}::BIN/OUTPUT.COM', commands='step\nrun\n')
        if not step['ok'] or stop['status'] != 'halt' or stop['guest_output'] != list(b'OK\r\n'):
            raise SystemExit(f'ZIP DOS debugging failed: {stop["status"]}, {stop["text"]}')
        extracted = Path(temp)/'extracted'
        run(utility, '--dos-extract', archive, extracted)
        if ('2 executable candidates' not in listed
                or (extracted/'BIN/OUTPUT.COM').read_bytes() != code):
            raise SystemExit('standalone ZIP list/extract failed')
        out_rs = Path(temp)/'native_pil.rs'
        run(exe, '--emit-native-pil', com, out_rs)
        generated = out_rs.read_text()
        image = out_rs.with_suffix('.pilimg').read_bytes()
        if not image.startswith(b'PILIMG02') or 'pil_run_application_v1' not in generated:
            raise SystemExit('unexpected --emit-native-pil output')
    print('Runtime CLI, debugger, raw input, COM/MZ and ZIP checks passed')
