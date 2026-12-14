#!/usr/bin/env python3
"""Export a strict user tree from dev. main is never a merge of the dev tree."""
from pathlib import Path
import argparse,hashlib,json,os,re,subprocess,sys,zipfile
ROOT=Path(__file__).resolve().parents[1]
# Explicit run/build inputs only. Tests and development documents cannot leak
# through a broad repository copy. These patterns are intentionally narrow.
PATTERNS=('src/*.rs','src/dos/*.rs','src/host/*.rs','src/block_compiler/*.rs','crates/pil-ir/Cargo.toml','crates/pil-ir/src/*.rs','crates/pil-cpu/Cargo.toml','crates/pil-cpu/src/*.rs','crates/pil-cpu/src/block_compiler/*.rs','crates/pil-cpu/src/precompiled/*.rs','crates/pil-pc/Cargo.toml','crates/pil-pc/src/*.rs','crates/pil-bios/Cargo.toml','crates/pil-bios/src/*.rs','crates/pil-bios/src/font8x8.txt','crates/pil-bios/src/font8x16.txt','crates/pil-z80/Cargo.toml','crates/pil-z80/src/*.rs','crates/pil-z80/examples/*.rs','isa/i386/*.pil','isa/i486/*.pil','isa/i586/*.pil','isa/i686/*.pil','isa/z80/*.pil','programs/selftest.hex','programs/selftest.lst','programs/hello.hex','programs/hello.lst','programs/factorials.hex','programs/factorials.lst','programs/loop.hex','programs/loop.lst',
          'Cargo.toml','Cargo.lock','.gitattributes','pildos.conf.example','win95.conf','tools/PILdos.vbs','tools/PILdos.ico','tools/PILdos.sh','tools/PILdos.png','tools/PILmedia.vbs','tools/PILmedia.cmd','tools/PILimages.cmd','tools/PILbuild.cmd','tools/make_retro_shortcut.py','programs/dos/*','tools/dos_terminal.py','tools/termux_web.py','tools/termux_web.html','tools/runtime_startup.py','tools/build_termux.sh','tools/makeshortcut.py','tools/pil_debugger.py','tools/build.sh','tools/build.ps1',
          'tools/debug.sh','tools/debug.ps1','tools/bench.sh','tools/bench.ps1','tools/compare.sh','tools/compare.ps1','tools/mandelbrot.sh','tools/mandelbrot.ps1','tools/compile_application.py')
DOCUMENTS={'README.md':'README.md','DEBUGGER.md':'docs/DEBUGGER.md',
           'REFERENCES_AND_CREDITS.md':'docs/REFERENCES_AND_CREDITS.md',
           'RELEASE_NOTES.md':'docs/RELEASE_NOTES.md','FEATURE_MATRIX.md':'docs/FEATURE_MATRIX.md'}
PATTERNS += ('tools/plot_perf.py', 'tools/download_software.py', 'tools/makecpmshortcut.py',
             'docs/software/catalog.json', 'docs/SOFTWARE_DOWNLOADS.md')
TEST_MODULE=re.compile(r'(?m)^#\[cfg\(test\)\]\n#\[path[^\n]*\]\nmod \w+;\n?')

def runtime_rust(data):
    # Git checkouts/editors may use CRLF on Windows. Strip development-only
    # external test modules from either checkout format, before packaging.
    return (TEST_MODULE.sub('',data.decode().replace('\r\n','\n')).rstrip('\n')+'\n').encode()

def export(destination,source_ref):
    if destination.exists() and any(destination.iterdir()):
        raise SystemExit('destination must be empty; refusing to overwrite existing work')
    destination.mkdir(parents=True,exist_ok=True)
    files={}
    for pattern in PATTERNS:
        matched=sorted(path for path in ROOT.glob(pattern) if path.is_file())
        if not matched:raise SystemExit(f'missing runtime input: {pattern}')
        for path in matched:
            relative=path.relative_to(ROOT).as_posix();data=path.read_bytes()
            if path.suffix=='.rs':data=runtime_rust(data)
            files[relative]=data
    for source,target in DOCUMENTS.items():files[target]=(ROOT/'delivery/source'/source).read_bytes()
    files['docs/PIL_REFERENCE.md']=(ROOT/'docs/LANGUAGE.md').read_bytes()
    files['docs/DOS_PROBE.md']=(ROOT/'docs/DOS_PROBE.md').read_bytes()
    files['docs/CONTAINERS.md']=(ROOT/'docs/CONTAINERS.md').read_bytes()
    files['docs/DOS_CONFIG.md']=(ROOT/'docs/DOS_CONFIG.md').read_bytes()
    files['docs/DOS_CONSOLE.md']=(ROOT/'docs/DOS_CONSOLE.md').read_bytes()
    files['docs/DOS_INSTALL_MEDIA.md']=(ROOT/'docs/DOS_INSTALL_MEDIA.md').read_bytes()
    files['docs/TERMUX_WEB.md']=(ROOT/'docs/TERMUX_WEB.md').read_bytes()
    files['docs/DOS_GAMES.md']=(ROOT/'docs/development/DOS_GAMES.md').read_bytes()
    files['docs/NATIVE_APPLICATIONS.md']=(ROOT/'docs/NATIVE_APPLICATIONS.md').read_bytes()
    files['.gitignore']=b'/PILdos-perf-*.csv\n/PILdos-perf-*.svg\n/target/\n/images/\n/driveD/\n/cpm_disks/\n/pildos.conf\n'
    version=re.search(r'^version = "([^"]+)"',(ROOT/'Cargo.toml').read_text(),re.M)[1]
    files['DELIVERY.json']=(json.dumps({'version':version,'source_commit':source_ref,
        'source_branch':'dev','layout':'runtime-source','build':'sh tools/build.sh',
        'debug':'sh tools/debug.sh'},indent=2)+'\n').encode()
    files['SHA256SUMS']=''.join(hashlib.sha256(data).hexdigest()+'  '+path+'\n' for path,data in sorted(files.items())).encode()
    for relative,data in files.items():
        path=destination/relative;path.parent.mkdir(parents=True,exist_ok=True);path.write_bytes(data)
    # Validate local doc links and that stripped test modules cannot require dev.
    for relative,data in files.items():
        if relative.endswith('.md'):
            for link in re.findall(r'\]\(([^)]+)\)',data.decode()):
                if '://' not in link and not link.startswith('#'):
                    target=(Path(relative).parent/link.split('#')[0]).as_posix()
                    if target not in files:raise SystemExit(f'broken user link: {relative}: {link}')
        if relative.endswith('.rs') and TEST_MODULE.search(data.decode()):raise SystemExit(f'test module leaked: {relative}')
    print(f'Exported {len(files)} user files from {source_ref} to {destination}')

def verify(destination):
    env=os.environ.copy();env['CARGO_TARGET_DIR']=str(destination/'target')
    # Runtime builds must stand alone, including a harmless cargo test invocation:
    # dev-only modules have been removed instead of leaving dangling test paths.
    for command in [['cargo','build','--locked'],['cargo','test','--locked']]:
        subprocess.run(command,cwd=destination,env=env,check=True)
    windows=os.name=='nt'
    script=['pwsh','-NoProfile','-File','tools/debug.ps1'] if windows else ['sh','tools/debug.sh']
    subprocess.run(script+(['-Check'] if windows else ['--check']),cwd=destination,env=env,check=True)
    result=subprocess.run(script,cwd=destination,env=env,input='serial rx 41\nrun 1000\ncheck\nserial tx\ndemo hello\nrun 1000\nserial tx\ndemo factorials\ntime 1000\ncheck\ndemo extensions\nrun 1000\ncheck\nbench 16 2\ncache stats\ncache off\nbench 16 2\ncache on\nstress 2\nquit\n',text=True,capture_output=True,check=True)
    if not all(text in result.stdout for text in ['PASS: selftest','serial output: 41 | A','TX: 41','Hello, world!\\n','TX: 48 65 6c 6c 6f 2c 20 77 6f 72 6c 64 21 0a','PASS: factorials','PASS: extensions','PASS: counted-loop benchmark','PASS: factorial stress','cache=on (cold per sample)','cache=off (cold per sample)']):
        raise SystemExit('runtime debugger transcript failed:\n'+result.stdout+result.stderr)
    exe=destination/'target/debug'/('pil.exe' if windows else 'pil')
    generated=subprocess.check_output([str(exe),'--emit-rust','32','add_ram'],cwd=destination,env=env)
    source=destination/'target/generated.rs';source.write_bytes(generated)
    subprocess.run([os.environ.get('RUSTC','rustc'),'--edition=2021','--crate-type','lib',str(source),'--out-dir',str(destination/'target')],cwd=destination,env=env,check=True,capture_output=True)
    subprocess.run([str(exe),'--compare-backends','16','2'],cwd=destination,env=env,check=True)
    subprocess.run([str(exe),'--mandelbrot','8','8'],cwd=destination,env=env,check=True)
    com=destination/'target/dos-hello.com';mz=destination/'target/dos-hello.exe'
    for kind,path in [('com',com),('exe',mz)]:
        subprocess.run([str(exe),'--write-dos-hello',kind,str(path)],cwd=destination,env=env,check=True)
    dos=subprocess.check_output([str(exe),'--dos-probe',str(com),str(mz)],cwd=destination,env=env,text=True)
    if 'SUMMARY imported=2/2 exited=2' not in dos or dos.count('OUTPUT (escaped bytes): Hello, DOS!\\r\\n')!=2:
        raise SystemExit('standalone DOS probe failed:\n'+dos)
    archive=destination/'target/dos-programs.zip'
    with zipfile.ZipFile(archive,'w',zipfile.ZIP_DEFLATED)as z:
        z.write(com,'BIN/HELLO.COM');z.write(mz,'BIN/HELLO.EXE')
    listed=subprocess.check_output([str(exe),'--dos-list',str(archive)],cwd=destination,env=env,text=True)
    probed=subprocess.check_output([str(exe),'--dos-probe',str(archive)],cwd=destination,env=env,text=True)
    extracted=destination/'target/dos-extracted'
    subprocess.run([str(exe),'--dos-extract',str(archive),str(extracted)],cwd=destination,env=env,check=True)
    if '2 executable candidates' not in listed or 'SUMMARY imported=2/2 exited=2' not in probed or (extracted/'BIN/HELLO.COM').read_bytes()!=com.read_bytes():
        raise SystemExit('standalone ZIP list/probe/extract failed')
    subprocess.run([sys.executable,str(ROOT/'tools/verify_debug_service.py'),'--engine',str(exe),'--frontend',str(destination/'tools/pil_debugger.py')],cwd=destination,env=env,check=True)
    print('Standalone ZIP list/probe/extract passed')
    print('Standalone DOS COM/MZ hello import and execution passed')
    print('Standalone runtime build, launchers, serial transcript and compiled backend comparison passed')

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('destination',type=Path)
    parser.add_argument('--source-ref');parser.add_argument('--verify',action='store_true');args=parser.parse_args()
    source_ref=args.source_ref or subprocess.check_output(['git','rev-parse','HEAD'],cwd=ROOT,text=True).strip()
    destination=args.destination.resolve()
    # Protect both the dev checkout and any ancestor of it from accidental export.
    if destination==ROOT or destination in ROOT.parents:raise SystemExit('destination must not contain the dev checkout')
    export(destination,source_ref)
    if args.verify:verify(destination)

