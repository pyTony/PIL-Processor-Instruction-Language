#!/usr/bin/env python3
"""Export a strict user tree from dev. main is never a merge of the dev tree."""
from pathlib import Path
import argparse,hashlib,json,os,posixpath,re,subprocess,sys,tempfile
ROOT=Path(__file__).resolve().parents[1]
# Explicit run/build inputs only. Tests and development documents cannot leak
# through a broad repository copy. These patterns are intentionally narrow.
PATTERNS=('src/*.rs','src/bin/pil-files.rs','src/dos/*.rs','src/host/*.rs','src/block_compiler/*.rs','crates/pil-ir/Cargo.toml','crates/pil-ir/src/*.rs','crates/pil-cpu/Cargo.toml','crates/pil-cpu/src/*.rs','crates/pil-cpu/src/block_compiler/*.rs','crates/pil-cpu/src/precompiled/*.rs','crates/pil-pc/Cargo.toml','crates/pil-pc/src/*.rs','crates/pil-bios/Cargo.toml','crates/pil-bios/src/*.rs','crates/pil-bios/src/font8x8.txt','crates/pil-bios/src/font8x16.txt','crates/pil-z80/Cargo.toml','crates/pil-z80/src/*.rs','crates/pil-z80/examples/pil_cpm.rs','isa/i386/*.pil','isa/i486/*.pil','isa/i586/*.pil','isa/i686/*.pil','isa/z80/*.pil',
          'Cargo.toml','Cargo.lock','.gitattributes','pildos.conf.example','win95.conf','tools/PILdos.vbs','tools/PILdos.sh','tools/PILmedia.vbs','tools/PILmedia.cmd','tools/PILimages.cmd','tools/PILbuild.cmd','tools/dos_terminal.py','tools/termux_web.py','tools/termux_web.html','tools/runtime_startup.py','tools/build_termux.sh','tools/pil_debugger.py','tools/build.sh','tools/build.ps1',
          'tools/plot_perf.py','tools/debug.sh','tools/debug.ps1','tools/compile_application.py','tools/install_env.py',
          'launcher/README.md','launcher/PILlauncher.cmd','launcher/PILlauncher.sh','launcher/make_launcher_shortcut.py','launcher/pil_launcher.py','launcher/pil_launch_settings.py','launcher/pil_snapshots.py','launcher/pil_media.py','launcher/pil_installer.py','launcher/icons/*.ico','launcher/icons/*.png')
DOCUMENTS={'README.md':'README.md','USAGE.md':'docs/USAGE.md',
           'PYTHON_EXTRAS.md':'docs/PYTHON_EXTRAS.md',
           'PYTHON_EXAMPLES.md':'docs/PYTHON_EXAMPLES.md',
           'EXAMPLES.md':'docs/EXAMPLES.md','CREDITS.md':'docs/CREDITS.md'}
PATTERNS += ('.cargo/config.toml', 'tools/download_software.py', 'docs/software/catalog.json', 'docs/TIMELINE.html')
# No demonstration images, benchmark drivers, test modules or development tools.
DEV_FILES = {"src/form_generator.rs", "src/native.rs", "src/mandelbrot.rs", "crates/pil-z80/src/tests.rs"}
DEV_ATTR = re.compile(rb'(?m)^\s*#\[(?:test\]|cfg\((?:test\)|all\(test,|.*"(?:development|test-support)"))')

# Only a development checkout builds the guest programs installed on D.
DEV_FILES.add("src/host/own_programs.rs")


def release_notes():
    notes = (ROOT / 'delivery/source/RELEASE_NOTES.md').read_bytes()
    return notes.split(b"\n# PIL ", 1)[0].rstrip() + b"\n"


def strip_dev_sections(data):
    lines = []
    skipping = False
    for line in data.decode().splitlines(keepends=True):
        if line.strip() in ("# dev-only begin", "# dev-only end"):
            if skipping == line.strip().endswith("begin"):
                raise ValueError("unbalanced development section")
            skipping = not skipping
        elif not skipping and not line.rstrip().endswith("# dev-only"):
            lines.append(line)
    if skipping:
        raise ValueError("unterminated development section")
    return "".join(lines)


def runtime_frontend(data, name="pil_debugger.py"):
    result = strip_dev_sections(data)
    compile(result, name, "exec")
    return result.encode()


def runtime_manifest(path, data):
    text = data.decode()
    if path == "Cargo.toml":
        text = text.replace('default = ["dine-library", "development"]', 'default = ["dine-library"]')
        text = re.sub(r'(?m)^# The runtime export omits .*\n', '', text)
        text = re.sub(r'(?ms)^\[dev-dependencies\]\n.*?(?=^# Omit DWARF)', '', text)
    # pil-z80 needs crossterm for the interactive CP/M example target.
    text = re.sub(r'(?m)^development = .*\n', '', text)
    text = re.sub(r'(?ms)^# Helpers that only tests use.*?^test-support = \[\]\n', '', text)
    if 'test-support' in text or '"development"' in text:
        raise ValueError(f"unfiltered build features in {path}")
    return text.rstrip().encode() + b'\n'


def filter_sources(files):
    # Use Rust syntax spans, not brace counting or line slicing. Only staged
    # copies are modified. The parser and its dependencies stay on dev.
    inputs = [p for p, data in files.items() if p.endswith('.rs') and DEV_ATTR.search(data)]
    if not inputs:
        return
    with tempfile.TemporaryDirectory() as temp:
        stage = Path(temp)
        for i, name in enumerate(inputs):
            (stage / str(i)).write_bytes(files[name])
        command = ['cargo', 'run', '--quiet', '--locked', '--manifest-path',
                   str(ROOT / 'tools/runtime_filter/Cargo.toml'), '--target-dir',
                   str(ROOT / 'target/runtime-filter'), '--', *map(str, range(len(inputs)))]
        subprocess.run(command, cwd=stage, check=True)
        for i, name in enumerate(inputs):
            data = (stage / str(i)).read_bytes().rstrip(b'\n') + b'\n'
            if DEV_ATTR.search(data):
                raise ValueError(f"unfiltered development item in {name}: {DEV_ATTR.search(data)[0]!r}")
            files[name] = data


def export(destination,source_ref,source_branch='dev'):
    if destination.exists() and any(destination.iterdir()):
        raise SystemExit('destination must be empty; refusing to overwrite existing work')
    destination.mkdir(parents=True,exist_ok=True)
    files={}
    for pattern in PATTERNS:
        matched=sorted(path for path in ROOT.glob(pattern) if path.is_file())
        if not matched:raise SystemExit(f'missing runtime input: {pattern}')
        for path in matched:
            relative=path.relative_to(ROOT).as_posix();data=path.read_bytes()
            if relative in DEV_FILES:continue
            if re.search(r'(^|/)(tests?|benches|fixtures)(/|\.rs$)|(_tests?|_bench)\.rs$', relative):
                raise SystemExit(f"unexpected test input: {relative}")
            if relative == '.cargo/config.toml':
                data = strip_dev_sections(data).rstrip().encode() + b'\n'
            if path.name=='Cargo.toml':data=runtime_manifest(relative,data)
            if path.suffix=='.rs':data=data.replace(b'\r\n',b'\n').rstrip(b'\n')+b'\n'
            if relative in ('tools/pil_debugger.py', 'tools/dos_terminal.py'):
                data = runtime_frontend(data, relative)
            files[relative]=data
    filter_sources(files)
    for source,target in DOCUMENTS.items():files[target]=(ROOT/'delivery/source'/source).read_bytes()
    files['.gitignore']=b'/PILpc-stops.jsonl\n/PILpc-snapshots.jsonl\n/PILpc-text-*.txt\n/PILpc-com1-*.log\n/PILpc-perf-*.csv\n/PILpc-perf-*.svg\n/PILpc-frame-*.bmp\n/PILpc-sample-*.jsonl\n/PILdos-stops.jsonl\n/PILdos-snapshots.jsonl\n/PILdos-text-*.txt\n/PILdos-com1-*.log\n/PILdos-perf-*.csv\n/PILdos-perf-*.svg\n/PILdos-frame-*.bmp\n/PILdos-sample-*.jsonl\n/target/\n/images/\n/driveD/\n/cpm_disks/\n/envs/\n/pildos.conf\n'
    version=re.search(r'^version = "([^"]+)"',(ROOT/'Cargo.toml').read_text(),re.M)[1]
    files['DELIVERY.json']=(json.dumps({'version':version,'source_commit':source_ref,
        'source_branch':source_branch,'layout':'runtime-source','build':'sh tools/build.sh',
        'debug':'sh tools/debug.sh'},indent=2)+'\n').encode()
    files['SHA256SUMS']=''.join(hashlib.sha256(data).hexdigest()+'  '+path+'\n' for path,data in sorted(files.items())).encode()
    for relative,data in files.items():
        path=destination/relative;path.parent.mkdir(parents=True,exist_ok=True);path.write_bytes(data)
    # Validate local links against the actual delivery layout.
    for relative,data in files.items():
        if relative.endswith('.md'):
            for link in re.findall(r'\]\(([^)]+)\)',data.decode()):
                if '://' not in link and not link.startswith('#'):
                    target=posixpath.normpath((Path(relative).parent/link.split('#')[0]).as_posix())
                    if target not in files:raise SystemExit(f'broken user link: {relative}: {link}')
    print(f'Exported {len(files)} user files from {source_ref} to {destination}')

def check_tree(exported, checkout):
    """Only the GitHub workflow lives outside the runtime export on main."""
    names = subprocess.check_output(['git', 'ls-files', '-z'], cwd=checkout).decode().split('\0')
    tracked = set(filter(None, names)) - {'.github/workflows/runtime.yml'}
    expected = {p.relative_to(exported).as_posix() for p in exported.rglob('*') if p.is_file()}
    changes = sorted(name for name in expected & tracked if
                     (checkout/name).is_symlink() or not (checkout/name).is_file()
                     or (checkout/name).read_bytes() != (exported/name).read_bytes())
    if tracked != expected or changes:
        raise SystemExit(f'Runtime mismatch. Extra: {sorted(tracked-expected)}. '
                         f'Missing: {sorted(expected-tracked)}. Changed: {changes}')
    print(f'All {len(expected)} runtime files match the source export')


def verify(destination):
    from verify_runtime import verify_runtime
    env = os.environ.copy()
    env['CARGO_TARGET_DIR'] = str(destination/'target')
    for command in [['cargo','build','--locked'], ['cargo','check','--locked','--all-targets']]:
        subprocess.run(command, cwd=destination, env=env, check=True)
    windows = os.name == 'nt'
    script = ['pwsh','-NoProfile','-File','tools/debug.ps1'] if windows else ['sh','tools/debug.sh']
    exe = destination/'target/debug'/('pil.exe' if windows else 'pil')
    verify_runtime(exe, destination, script, env)
    if (destination/'target/programs').exists():
        raise SystemExit('unexpected generated program directory')


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('destination',type=Path)
    parser.add_argument('--check-tree',type=Path,help='Compare an existing runtime checkout against the export')
    parser.add_argument('--source-branch',default='dev')
    parser.add_argument('--source-ref');parser.add_argument('--verify',action='store_true');args=parser.parse_args()
    source_ref=args.source_ref or subprocess.check_output(['git','rev-parse','HEAD'],cwd=ROOT,text=True).strip()
    destination=args.destination.resolve()
    # Protect both the dev checkout and any ancestor of it from accidental export.
    if destination==ROOT or destination in ROOT.parents:raise SystemExit('destination must not contain the dev checkout')
    export(destination,source_ref,args.source_branch)
    if args.check_tree:check_tree(destination,args.check_tree.resolve())
    if args.verify:verify(destination)

