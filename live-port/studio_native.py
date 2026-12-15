from pathlib import Path
import hashlib, json, os, platform, re, shutil, subprocess, time, urllib.error, urllib.request

def prepare(root):
    """Use the exact decoders pinned by the launcher in an isolated CI profile."""
    launcher=Path('live-port/VoiceFollowing.command').read_text()
    cpu={'arm64':'arm64','x86_64':'x64'}[platform.machine()]
    tools=root/'StemBatch/.tools'
    for name in ('ffmpeg','ffprobe'):
        if platform.system() == 'Linux':
            shutil.copy2(shutil.which(name),tools/name)
            continue
        packed,plain=re.search(name+'-'+cpu+r'\) packed=([a-f0-9]{64}); plain=([a-f0-9]{64})',launcher).groups()
        archive=root/(name+'.gz')
        url=f'https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1/{name}-darwin-{cpu}.gz'
        subprocess.run(['curl','-fsSL','--retry','2','--max-time','90','-o',archive,url],check=True)
        assert hashlib.sha256(archive.read_bytes()).hexdigest()==packed
        target=tools/name
        with target.open('xb') as f:subprocess.run(['gzip','-dc',archive],stdout=f,check=True)
        assert hashlib.sha256(target.read_bytes()).hexdigest()==plain
        target.chmod(0o700)
        subprocess.run([target,'-version'],stdout=subprocess.DEVNULL,check=True)
    song='0123456789abcdef'
    media=Path('data/imported-songs')/song
    (root/media).mkdir(parents=True)
    for role,hz in [('audio',440),('other',330)]:
        subprocess.run([tools/'ffmpeg','-v','error','-f','lavfi','-i',f'sine=frequency={hz}:sample_rate=44100:duration=2','-ac','2','-b:a','320k',root/media/(role+'.mp3')],check=True)
    catalog={'songs':[dict(id=song,title='Studio test',artist='VF',audio=str(media/'audio.mp3'),audioFormat='mp3',frames=88200,sampleRate=44100,tracks=[dict(id='other',label='Altri',format='mp3',defaultGain=65,file=str(media/'other.mp3'))])]}
    (root/'data/catalog.json').write_text(json.dumps(catalog))

def exercise(root,url):
    def api(path,body=None):
        req=urllib.request.Request(url+'api/'+path,data=json.dumps(body).encode() if body is not None else None,headers={'Origin':url.rstrip('/'),'Content-Type':'application/json'})
        try:
            with urllib.request.urlopen(req,timeout=30) as resp:return json.load(resp)
        except urllib.error.HTTPError as e:
            raise RuntimeError(path,e.code,e.read(400)) from e
    song='0123456789abcdef'
    # A model can be discoverable even when the host rejects all downloads.
    # Check the clean profile without downloading weights or accepting terms.
    strings = next(p for p in api('model-status')['localProfiles'] if p['id']=='studio-strings')
    required = int(strings['download']['totalBytes']) + 64 * 1024 * 1024
    assert shutil.disk_usage(root / 'StemBatch').free >= required, 'Insufficient space on test volume'
    assert strings['diskReady'] is True, 'Fresh profile rejected the available volume'
    print('PASS Studio model storage', platform.machine(), flush=True)
    route='track-recalculations'
    assert api(route+'?songId='+song)['job'] is None
    print('PASS Studio API',platform.machine(),flush=True)
    if os.environ.get('VF_TEST_DEMUCS')=='1':
        profile='cpu6'
        subprocess.run([root/'StemBatch/.tools/stembatch-rs','install-profile',root/'StemBatch','cpu6','--consent'],check=True,timeout=160)
    elif os.environ.get('VF_TEST_GUITAR')=='1':
        profile='studio-guitar'
    else:return
    media=root/'data/imported-songs'/song
    before={f:hashlib.sha256(f.read_bytes()).digest() for f in media.glob('*.mp3')}
    if profile!='cpu6':api('model-download-profile',{'id':profile,'consent':True})
    for _ in range(90):
        model=next(m for m in api('state')['separationProfiles' if profile=='cpu6' else 'studioProfiles'] if m['id']==profile)
        if model['available']:break
        time.sleep(1)
    assert model['available'],model
    job=api(route,dict(songId=song,modelId=profile,sourceRole='other',targetRole='guitar'))
    task=route+'/'+job['id']
    for _ in range(180):
        time.sleep(1)
        job=api(task)
        if job['status'] not in ('running','queued'):break
    assert job['status']=='ready',job
    with urllib.request.urlopen(url+'api/'+task+'/audio/guitar',timeout=10) as r:
        audio=r.read()
    assert len(audio)>1000
    preview=root/'guitar-preview.mp3'
    preview.write_bytes(audio)
    def decoded_frames(path):
        pcm=subprocess.check_output([root/'StemBatch/.tools/ffmpeg','-v','error','-i',path,'-f','s16le','-ar','44100','-ac','2','-'],timeout=20)
        return len(pcm)//4
    frames=(decoded_frames(media/'other.mp3'),decoded_frames(preview))
    print('PCM frames source / preview',frames,flush=True)
    assert frames==(88200,88200),frames
    saved=api(task+'/accept',{'roles':['guitar']})
    assert saved['status']=='accepted',saved
    assert all(hashlib.sha256(f.read_bytes()).digest()==h for f,h in before.items())
    assert {'other','guitar'}<={x['id'] for x in api('state')['library'][0]['tracks']}
    print('PASS Studio guitar preview and commit',platform.machine(),profile,len(audio),flush=True)
