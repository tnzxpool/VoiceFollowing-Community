import sys, pathlib, subprocess, re, time, urllib.request, json
root = pathlib.Path(sys.argv[1]).resolve()
if sys.platform == 'darwin':
    log = pathlib.Path.home()/'Library/Application Support/VoiceFollowing/Studio-1.1.0-RC3-r9/Studio.log'
    assert not log.exists()
    proc = subprocess.Popen(['open','-W',str(root),'--args','--install-audio-tools'])
else:
    log = root.parent/'server.log'
    proc = subprocess.Popen(['./vf-server-rs','--portable','--enable-archive-import','--enable-original-import','--port','0'],cwd=root/'Programma',stdout=log.open('wb'),stderr=subprocess.STDOUT)
for _ in range(600):
    message = log.read_text(errors='replace') if log.exists() else ''
    url = re.search(r'http://127\.0\.0\.1:\d+/',message)
    if url or proc.poll() is not None: break
    time.sleep(.2)
assert url, message[-1000:]
base = url.group()
def read(path):
    return urllib.request.urlopen(base+path,timeout=30).read()
profiles = json.loads(read('api/state'))['studioProfiles']
print(len(profiles), 'profiles',sum(bool(p['engineReady']) for p in profiles),'ready')
assert len(profiles)==31 and all(p['engineReady'] for p in profiles)
assert b'RC3 r9' in read('app.js') and b'/app.js' in read('')
if sys.platform=='darwin':
    urllib.request.urlopen(urllib.request.Request(base+'api/session/exit',data=b'',headers={'Origin':base[:-1],'X-VF-Exit':'desktop'}))
    assert proc.wait(25)==0
else:
    proc.terminate()
    proc.wait(10)
