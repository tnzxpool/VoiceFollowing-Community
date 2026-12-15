from pathlib import Path
import tempfile, subprocess, shutil, os, sys, json, urllib.request, re
os.umask(0o077)
with tempfile.TemporaryDirectory() as temp:
    root = Path(temp).resolve()
    for folder in ('data','ui','StemBatch/.tools/rust-separator','.runtime'):
        (root/folder).mkdir(parents=True,exist_ok=True)
    (root/'VF-PORTABLE-EXPERIMENTAL').write_bytes(b'voicefollowing-portable-prototype-v1\n')
    (root/'data/catalog.json').write_bytes(b'{"songs":[]}')
    (root/'data/state.json').write_bytes(b'{"setlists":[],"pendingSongs":{}}')

    binaries=Path(sys.argv[1])
    if (binaries/'ui').is_dir():
        shutil.copytree(binaries/'ui',root/'ui',dirs_exist_ok=True)
    else:
        shutil.copyfile('prototypes/vf-portable/index.html',root/'ui/index.html')
    app=root/'vf-server-rs'
    runner=root/'StemBatch/.tools/stembatch-rs'
    shutil.copy2(binaries/app.name,app)
    runner_source=binaries/runner.name
    if not runner_source.exists():runner_source=Path(sys.argv[2])/runner.name
    shutil.copy2(runner_source,runner)
    if len(sys.argv)>2:
        tools=Path(sys.argv[2])
        ort='libonnxruntime.so.1' if sys.platform.startswith('linux') else 'libonnxruntime.dylib'
        for name in ('stem-specialist','stems-rs',ort):
            shutil.copy2(tools/name,runner.parent/name)
        import studio_native
        studio_native.prepare(root)
    run=subprocess.run([runner],capture_output=True,timeout=10)
    assert b'stembatch-rs' in run.stderr+run.stdout
    cmd=[app,'--portable','--port','0']
    child=subprocess.Popen(cmd,cwd=root,stdout=subprocess.PIPE,text=True)
    try:
        url=child.stdout.readline().strip().split()[-1]
        assert re.fullmatch(r'http://127\.0\.0\.1:\d+/',url)
        for route in ['','api/state','api/jobs']:
            with urllib.request.urlopen(url+route,timeout=6) as result:
                data=result.read()
                assert result.status==200 and data
                if route:json.loads(data)
                if route=='api/state' and len(sys.argv)>2:
                    state=json.loads(data)
                    filters=state['capabilities']['studioFilters']
                    profiles=state['studioProfiles']
                    ids={p['id'] for p in profiles}
                    assert len(ids)==31 and all(p['engineReady'] for p in profiles),profiles
                    assert ids=={m for _,_,m in filters if m.startswith('studio-')}
                    assert ['other','guitar','studio-guitar'] in filters
                    assert ['strings','violin','studio-violin'] in filters
                    print('PASS Studio profiles',len(ids),len(filters))
                print('PASS',route,len(data))
        if len(sys.argv)>2:studio_native.exercise(root,url)
        duplicate=subprocess.run(cmd,cwd=root,capture_output=True,timeout=10)
        assert duplicate.returncode and 'già aperto' in duplicate.stderr.decode(),duplicate
        assert child.poll() is None
        print('PASS single instance',os.uname().machine)
    finally:
        if child.poll() is None:child.terminate()
        child.wait(timeout=10)
