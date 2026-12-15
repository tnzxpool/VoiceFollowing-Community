"""Test distribution files, not a local debug build. Only run with explicit consent to fetch CPU6."""
from pathlib import Path
import tempfile, subprocess, shutil, os, sys, json, urllib.request, re, time, hashlib, platform, signal
def call(*args,timeout=90,**kw):
    return subprocess.run(args,timeout=timeout,check=True,**kw)
def verify(pkg, expected):
    with open(pkg,"rb") as f:actual=hashlib.sha256(f.read()).hexdigest()
    if actual!=expected:raise ValueError("SHA-256 mismatched")
arch={'x86_64':'x86_64','arm64':'aarch64'}[platform.machine()]
digests={'x86_64':'2bad8c04c94c9883ec92cbd4de08a7616ee9f3672ad4fd61000370b6ec5788c1','aarch64':'0ee650dfdfaa4daad7db7d51ffff069028984155a93119e820bfc1b95628fb6b'}
os.umask(0o077)
with tempfile.TemporaryDirectory() as work:
    home=Path(work).resolve()
    name='VoiceFollowing-Studio-'+arch
    archive=home/(name+'.zip')
    call('curl','-fsSL','--retry','2','--max-time','60','-o',archive,
         'https://github.com/tnzxpool/VoiceFollowing-Testers/releases/download/studio-mac-0.1.0/'+archive.name)
    verify(archive,digests[arch])
    call('ditto','-x','-k',archive,home)
    root=home/name/'Programma'
    tools=root/'StemBatch/.tools'
    for f in [root/'vf-server-rs',tools/'stembatch-rs',tools/'stems-rs',tools/'libonnxruntime.dylib']:
        call('codesign','--verify','--strict',f)
        call('lipo',f,'-verify_arch',platform.machine())
    print("verified Apple binaries",arch,flush=True)
    for name in ['ffmpeg','ffprobe']:
        shutil.copy2(shutil.which(name),tools/name)
    source=home/'prova.mp3'
    call('ffmpeg','-v','error','-f','lavfi','-i','sine=frequency=440:duration=5','-ar','44100','-ac','2',source)
    call(tools/'stembatch-rs','install-profile',root/'StemBatch','cpu6','--consent',timeout=160)
    proc=subprocess.Popen([root/'vf-server-rs','--portable','--port','0'],cwd=root,stdout=subprocess.PIPE,text=True,start_new_session=True)
    try:
        url=proc.stdout.readline().strip().split()[-1]
        assert re.fullmatch(r'http://127\.0\.0\.1:\d+/',url)
        def api(name,body=None):
            r=urllib.request.Request(url+'api/'+name,data=body,headers={'Origin':url.rstrip('/'),'Content-Type':'audio/mpeg'})
            with urllib.request.urlopen(r,timeout=30) as raw:return json.load(raw)
        state=api('state')
        print(state['separationProfiles'],flush=True)
        assert state['capabilities']['mp3Prepare']
        task=api('mp3?artist=VF&title=Prova&model=cpu6',source.read_bytes())
        for n in range(90):
            time.sleep(2)
            state=api('state')
            if state['library'] or any(j['status'] in ['failed','error'] for j in state['jobs']):break
        print(str(state['jobs'])[:800],flush=True)
        assert state['library'] and len(state['library'][0]['tracks'])==6
        files=list((root/'StemBatch/collections').rglob('separated-mp3/*.mp3'))
        assert len(files)==7,len(files)
        for f in files:
            decoded=call('ffmpeg','-v','error','-i',f,'-f','s16le','-ar','44100','-ac','2','-',stdout=subprocess.PIPE)
            assert len(decoded.stdout)==220500*4,(f,len(decoded.stdout))
        print('PASS native Studio 6 stems and reference, exact frame count',arch)
    finally:
        if proc.poll() is None:os.killpg(proc.pid,signal.SIGTERM)
        proc.wait(timeout=10)
