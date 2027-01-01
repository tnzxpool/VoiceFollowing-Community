import sys, pathlib, subprocess, re, time, urllib.request, json
root = pathlib.Path(sys.argv[1]).resolve()
if sys.platform == 'darwin':
    log = pathlib.Path.home()/'Library/Application Support/VoiceFollowing/Studio-1.1.0-RC4/Studio.log'
    assert not log.exists()
    proc = subprocess.Popen(['open','-W',str(root),'--args','--install-audio-tools'])
else:
    log = root.parent/'server.log'
    proc = subprocess.Popen(['./VoiceFollowing.command'],cwd=root,stdout=log.open('wb'),stderr=subprocess.STDOUT)
for _ in range(600):
    message = log.read_text(errors='replace') if log.exists() else ''
    url = re.search(r'http://127\.0\.0\.1:\d+/',message)
    if url or proc.poll() is not None: break
    time.sleep(.2)
assert url, message[-1000:]
base = url.group()
def read(path):
    return urllib.request.urlopen(base+path,timeout=30).read()
state = json.loads(read('api/state'))
profiles = state['studioProfiles']
assert state['app']['version'] == '1.1.0 RC4'
assert not state['library'] and not state['jobs']
assert all(state['capabilities'][k] for k in ('trackPeaks', 'tempoLive', 'tempoPreview', 'beatMap'))
print(len(profiles), 'profiles',sum(bool(p['engineReady']) for p in profiles),'ready')
assert len(profiles)==35 and all(p['engineReady'] for p in profiles)
assert b'RC4' in read('') and b'vfPackagePlatform' in read('app.js') and b'/app.js' in read('')
urllib.request.urlopen(urllib.request.Request(base+'api/session/exit',data=b'',headers={'Origin':base[:-1],'X-VF-Exit':'desktop'}))
assert proc.wait(25)==0
# Run the CLI from the extracted package, including local library resolution.
tempo_root = root/'Contents/Resources/Studio' if sys.platform == 'darwin' else root
rubber = tempo_root/'Programma/StemBatch/.tools/tempo-preview/rubberband'
def check_tempo():
    import tempfile, wave
    with tempfile.TemporaryDirectory() as work:
        d=pathlib.Path(work)
        with wave.open(str(d/'in.wav'),'wb') as f:
            f.setparams((2,2,44100,0,'NONE',''))
            f.writeframes((b'\x00\x20\x00\x20'+bytes(4*22049))*4)
        (d/'map.txt').write_text('0 0\n22050 23205\n44100 46305\n88200 92610\n')
        subprocess.run([str(rubber),'-3','--centre-focus','-D','2.1','-M','map.txt',
                        'in.wav','out.wav'],cwd=d,check=True,timeout=30)
        with wave.open(str(d/'out.wav'),'rb') as f:
            assert f.getnchannels()==2 and f.getframerate()==44100
            assert abs(f.getnframes()-92610) < 4410 and any(f.readframes(f.getnframes()))
check_tempo()
