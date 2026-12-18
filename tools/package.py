#!/usr/bin/env python3
"""Package a tested native release build, retaining documentation and provenance."""
from pathlib import Path
from export_runtime import release_notes, runtime_frontend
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
    notes = Path(temp)/'RELEASE_NOTES.md'
    notes.write_bytes(release_notes())
    files={binary:binary.name, frontend:'pil_debugger.py', notes:'RELEASE_NOTES.md'}
    for src,dst in [('delivery/README.md','README.md'),('docs/LANGUAGE.md','PIL_REFERENCE.md'),
                    ('delivery/source/DOS_PROBE.md','DOS_PROBE.md'),('docs/CONTAINERS.md','CONTAINERS.md'),
                    ('delivery/debug.sh','debug.sh'),('delivery/debug.ps1','debug.ps1'),
                    ('delivery/source/DEBUGGER.md','DEBUGGER.md'),
                    ('delivery/source/REFERENCES_AND_CREDITS.md','REFERENCES_AND_CREDITS.md'),
                    ('delivery/source/FEATURE_MATRIX.md','FEATURE_MATRIX.md')]:
        files[root/src]=dst
    files[root/'pildos.conf.example']='pildos.conf.example'
    for path in ('tools/download_software.py', 'tools/makecpmshortcut.py',
                 'docs/software/catalog.json', 'docs/SOFTWARE_DOWNLOADS.md',
                 'docs/DOS_CONFIG.md', 'docs/DOS_INSTALL_MEDIA.md',
                 'docs/DOS_CONSOLE.md', 'docs/TERMUX_WEB.md'):
        files[root/path]=path
    with zipfile.ZipFile(dist/(name+'.zip'),'w',zipfile.ZIP_DEFLATED) as archive:
        manifest=[]
        # Keep the existing top-level configuration guide alongside the linked docs.
        for source,target in [*files.items(), (root/'docs/DOS_CONFIG.md','DOS_CONFIG.md')]:
            archive.write(source,'pil/'+target)
            manifest.append(hashlib.sha256(source.read_bytes()).hexdigest()+'  '+target)
        archive.writestr('pil/SHA256SUMS','\n'.join(sorted(manifest))+'\n')
    unpacked=Path(temp)/'unpacked'
    with zipfile.ZipFile(dist/(name+'.zip')) as archive:archive.extractall(unpacked)
    delivery=unpacked/'pil';exe=delivery/binary.name
    subprocess.run([sys.executable,'tools/download_software.py','--list'],cwd=delivery,check=True)
    exe.chmod(0o755) # Python extractall does not restore ZIP Unix permissions.
    launch=['pwsh','-NoProfile','-File','debug.ps1'] if os.name=='nt' else ['sh','debug.sh']
    verify_runtime(exe, delivery, launch, os.environ.copy())
print(dist/(name+'.zip'))
