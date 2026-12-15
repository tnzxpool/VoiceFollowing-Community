"""Run against a Studio server binary with an isolated profile and synthetic audio."""
import json
import math
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request


def exercise(app, ffmpeg):
    music = subprocess.check_output([
        ffmpeg, '-loglevel', 'error', '-f', 'lavfi', '-i', 'sine=frequency=440:duration=4',
        '-ar', '44100', '-ac', '2', '-f', 'mp3', 'pipe:1'])
    with subprocess.Popen(
        [app / 'vf-server-rs', '--portable', '--enable-original-import', '--port', '0'],
        cwd=app, env=dict(os.environ, VF_DESKTOP_SESSION='1'), stdout=subprocess.PIPE,
        text=True,
    ) as server:
        try:
            greeting = server.stdout.readline().strip()
            assert greeting, f'Studio failed to start (exit {server.poll()})'
            url = greeting.split()[-1]
            assert url.startswith('http://127.0.0.1:')
            headers = {'Origin': url[:-1]}

            def call(path, body=None, raw=False, expect=200):
                req = urllib.request.Request(url + 'api/' + path, headers=headers)
                if isinstance(body, bytes):
                    req.data = body
                    req.add_header('Content-Type', 'audio/mpeg')
                elif body is not None:
                    req.data = json.dumps(body).encode()
                    req.add_header('Content-Type', 'application/json')
                try:
                    with urllib.request.urlopen(req, timeout=15) as response:
                        assert response.status == expect
                        return response.read() if raw else json.load(response)
                except urllib.error.HTTPError as error:
                    if error.code != expect:
                        raise AssertionError((path, error.code, error.read()[:180])) from error

            state = call('state')
            assert state['capabilities']['originalImport']
            assert state['app']['canExit']
            assert 'registration' not in state['app']
            upload = 'portable-original?artist=Synthetic&title=Tone'
            call(upload, b'not an MP3', expect=400)
            song = call(upload, music, expect=201)
            assert not song['separated']
            call(upload, music, expect=400)
            assert len(call('state')['library']) == 1
            assert not list((app / 'data/media').glob('*.upload'))
            song_id = song['id']
            with urllib.request.urlopen(url+'media/'+song_id+'/original',timeout=10) as response:
                assert response.read() == music
            print('PASS MP3 import, invalid input, duplicate, original playback', flush=True)
            for _ in range(120):
                cap = call('live-pcm-capabilities?songId=' + song_id)
                if not cap.get('pending'):
                    break
                time.sleep(.1)
            assert cap['available'] and cap['sampleRate']==44100, cap
            sess = call('live-pcm/session', {'songId': song_id}, expect=201)
            payload = {'sessionId': sess['sessionId'], 'trackId': 'original', 'start': 0}
            call('live-pcm/activate', payload, expect=403)
            headers['X-VF-Live-Token'] = sess['token']
            call('live-pcm/activate', payload)
            track = 'track-pcm?sessionId='+sess['sessionId']+'&trackId=original&frames=16384'
            def read_block():
                block = call(track, raw=True)
                assert len(block)==16384*8, len(block)
                samples = struct.unpack('<32768f', block)
                assert all(map(math.isfinite, samples)) and max(samples)>.01
                return block
            first = read_block()
            call('live-pcm/seek', dict(payload, start=44100))
            read_block()
            call('live-pcm/seek', payload)
            assert read_block()==first
            call('live-pcm/deactivate', payload)
            call('live-pcm/close', {'sessionId': sess['sessionId']})
            call(track, raw=True, expect=403)
            print('PASS stereo PCM, seek, exact restart, deactivate, close', flush=True)
            headers.pop('X-VF-Live-Token')
            headers['X-VF-Exit']='desktop'
            call('session/exit', b'', raw=True, expect=204)
            assert server.wait(5)==0
            print('PASS desktop exit',flush=True)
        finally:
            if server.poll() is None:
                server.terminate()
                server.wait(5)


def main():
    ffmpeg = shutil.which('ffmpeg')
    if not ffmpeg:
        raise RuntimeError('ffmpeg required')
    with tempfile.TemporaryDirectory() as tmp:
        app=Path(tmp).resolve()/'Programma'
        for part in ('data','ui','StemBatch/.tools','sources','exports','.runtime'):
            (app/part).mkdir(parents=True)
        shutil.copy(sys.argv[1],app/'vf-server-rs')
        shutil.copy(ffmpeg,app/'StemBatch/.tools/ffmpeg')
        (app/'VF-PORTABLE-EXPERIMENTAL').write_bytes(b'voicefollowing-portable-prototype-v1\n')
        (app/'data/catalog.json').write_bytes(b'{"songs":[]}')
        (app/'data/state.json').write_bytes(b'{"setlists":[],"pendingSongs":{}}')
        exercise(app,ffmpeg)


if __name__ == '__main__':
    main()
