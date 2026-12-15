"""Verify staged VoiceFollowing Studio before making a tester archive."""
import json
from pathlib import Path
import sys
import hashlib

MANIFEST = 'Programma/MANIFESTO-PROTOTIPO.json'
CREMA = 'Programma/StemBatch/.tools/crema/crema_chords.onnx'
CREMA_SHA256 = '3222e641f23f668caabb48498d8d4db258216753af8d1da2753da002eb786c1e'


def inventory(root):
    for f in sorted(root.rglob('*')):
        if f.is_symlink():
            raise ValueError('Unexpected symbolic link '+str(f))
        if f.is_file() and f.relative_to(root).as_posix() != MANIFEST:
            digest = hashlib.sha256()
            with f.open('rb') as data:
                for block in iter(lambda: data.read(1048576), b''):
                    digest.update(block)
            yield {'path': f.relative_to(root).as_posix(), 'bytes': f.stat().st_size,
                   'sha256': digest.hexdigest()}


def check_manifest(root, rows):
    expected = {row['path']: row for row in rows}
    if len(expected) != len(rows):
        raise ValueError('Duplicate manifest entry')
    for actual in inventory(root):
        key = actual['path']
        entry = expected.pop(key, None)
        if entry is None or any(entry[k] != actual[k] for k in ('bytes', 'sha256')):
            raise ValueError('Unlisted or modified file '+key)
    if expected:
        raise ValueError('Missing file '+next(iter(expected)))


def verify(root):
    p=root/'Programma'
    config=json.loads((p/'portable.json').read_text(encoding='utf-8-sig'))
    if 'registration' in config or (p/'registration-public.json').exists():
        raise ValueError('Obsolete registration configuration')
    for exe in ['vf-server-rs','stembatch-rs']:
        paths=[f for f in p.rglob(exe+'*') if f.name in (exe,exe+'.exe')]
        if len(paths)!=1:
            raise ValueError('Missing or duplicate '+exe)
    if json.loads((p/'data/catalog.json').read_text())['songs']:
        raise ValueError('Private catalog')
    for f in root.rglob('*'):
        if f.relative_to(root).as_posix() == CREMA:
            if hashlib.sha256(f.read_bytes()).hexdigest() != CREMA_SHA256:
                raise ValueError('Unexpected CREMA model')
            if not all((f.parent/name).is_file() for name in ('LICENSE','NOTICE.md','CREMA.md')):
                raise ValueError('Missing CREMA notices')
            continue
        if f.is_file() and (f.name in ('registration.json','.env','jobs.json') or f.suffix.lower() in ('.pem','.sqlite3','.ckpt','.safetensors','.onnx','.mp3','.m4a','.pdb') or '.private' in f.parts):
            raise ValueError('Unexpected asset '+f.name)
    manifest=p/'MANIFESTO-PROTOTIPO.json'
    if manifest.exists():
        check_manifest(root, json.loads(manifest.read_text(encoding='utf-8-sig'))['files'])
    print('Studio contents and hashes OK')
if __name__=='__main__':
    verify(Path(sys.argv[1]))
