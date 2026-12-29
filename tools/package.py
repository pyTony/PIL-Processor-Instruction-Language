#!/usr/bin/env python3
"""Package a tested native release build, retaining clean user documentation."""
from pathlib import Path
from export_runtime import runtime_frontend
from verify_runtime import verify_runtime
import hashlib,os,platform,re,subprocess,sys,tempfile,zipfile
root=Path(__file__).resolve().parents[1]
build=Path(os.environ.get('CARGO_TARGET_DIR',root/'target'))
if not build.is_absolute():build=root/build
# Build the deliverable separately. Never replace the developer's current engine.
package_build = build/'runtime-package'
subprocess.run(['cargo','build','--release','--locked','--no-default-features',
                '--features','dine-library','--target-dir',str(package_build)],cwd=root,check=True)
binary=package_build/'release'/('pil.exe' if os.name=='nt' else 'pil')
version=re.search(r'^version = "([^"]+)"', (root/'Cargo.toml').read_text(),re.M)[1]
name=f'pil-{version}-{platform.system().lower()}-{platform.machine().lower()}'
dist=root/'dist';dist.mkdir(exist_ok=True)
with tempfile.TemporaryDirectory() as temp:
    frontend = Path(temp)/'pil_debugger.py'
    frontend.write_bytes(runtime_frontend((root/'tools/pil_debugger.py').read_bytes()))
    utility=binary.with_name("pil-files"+binary.suffix)
    files={binary:binary.name, utility:utility.name, frontend:'pil_debugger.py'}
    for src,dst in [('delivery/README.md','README.md'),
                    ('delivery/source/USAGE.md','USAGE.md'),
                    ('delivery/source/PYTHON_EXTRAS.md','PYTHON_EXTRAS.md'),
                    ('delivery/source/PYTHON_EXAMPLES.md','PYTHON_EXAMPLES.md'),
                    ('delivery/source/EXAMPLES.md','EXAMPLES.md'),
                    ('delivery/source/CREDITS.md','CREDITS.md'),
                    ('delivery/debug.sh','debug.sh'),
                    ('delivery/debug.ps1','debug.ps1')]:
        files[root/src]=dst
    files[root/'pildos.conf.example']='pildos.conf.example'
    for path in ('tools/download_software.py', 'tools/install_env.py', 'docs/software/catalog.json',
                 'launcher/README.md', 'launcher/PILlauncher.cmd', 'launcher/PILlauncher.sh',
                 'launcher/make_launcher_shortcut.py', 'launcher/pil_launcher.py',
                 'launcher/pil_launch_settings.py', 'launcher/pil_snapshots.py',
                 'launcher/pil_media.py', 'launcher/pil_installer.py'):
        files[root/path]=path
    for icon in sorted((root/'launcher'/'icons').glob('*')):
        if icon.is_file():
            files[icon] = icon.relative_to(root).as_posix()
    with zipfile.ZipFile(dist/(name+'.zip'),'w',zipfile.ZIP_DEFLATED) as archive:
        manifest=[]
        for source,target in files.items():
            archive.write(source,'pil/'+target)
            manifest.append(hashlib.sha256(source.read_bytes()).hexdigest()+'  '+target)
        archive.writestr('pil/SHA256SUMS','\n'.join(sorted(manifest))+'\n')
    unpacked=Path(temp)/'unpacked'
    with zipfile.ZipFile(dist/(name+'.zip')) as archive:archive.extractall(unpacked)
    delivery=unpacked/'pil';exe=delivery/binary.name
    subprocess.run([sys.executable,'tools/download_software.py','--list'],cwd=delivery,check=True)
    (delivery/utility.name).chmod(0o755)
    exe.chmod(0o755) # Python extractall does not restore ZIP Unix permissions.
    launch=['pwsh','-NoProfile','-File','debug.ps1'] if os.name=='nt' else ['sh','debug.sh']
    verify_runtime(exe, delivery, launch, os.environ.copy())
print(dist/(name+'.zip'))
