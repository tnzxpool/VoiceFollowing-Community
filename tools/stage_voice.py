"""Install the native speech runtime into a fresh Windows staging tree before manifest generation."""
from pathlib import Path
import argparse, shutil, json

def install(program, engine, runtime):
    program,engine,runtime=(p.resolve(strict=True) for p in (program,engine,runtime))
    if not (program/'vf-server-rs.exe').is_file() or not (program/'VF-PORTABLE-EXPERIMENTAL').is_file():
        raise ValueError('Usa la cartella Programma della nuova distribuzione Windows')
    dest=program/'VoiceEngine'
    marker=program/'portable.json'
    if dest.exists() or marker.exists():
        raise ValueError('Motore già presente. Usa una cartella di staging pulita.')
    payload=engine.read_bytes()
    if not all(token in payload for token in [b'/api/model',b'/api/command',b'audioCapture',b'modelLanguage']) or b'--no-open' in payload:
        raise ValueError('Serve vf_desktop.exe bilingue senza interfaccia demo')
    files=['libvosk.dll','libgcc_s_seh-1.dll','libstdc++-6.dll','libwinpthread-1.dll','THIRD_PARTY_NOTICES.md']
    dirs=['THIRD_PARTY_LICENSES','model/vosk-model-small-it-0.22','model/vosk-model-small-en-us-0.15']
    for name in files+[d+'/am/final.mdl' for d in dirs[1:]]:
        if not (runtime/name).is_file():raise FileNotFoundError(name)
    dest.mkdir()
    shutil.copyfile(engine,dest/'vf_desktop.exe')
    for name in files:shutil.copyfile(runtime/name,dest/name)
    for name in dirs:shutil.copytree(runtime/name,dest/name)
    with marker.open('x',encoding='utf8') as f:json.dump({'voiceEngine':'VoiceEngine','languages':['it','en-us']},f)

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for key in ['program','engine','runtime']:p.add_argument(key,type=Path)
    install(**vars(p.parse_args()))
