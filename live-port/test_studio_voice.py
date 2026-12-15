"""Black box test. Inputs are synthetic test phrases. No microphone is opened."""
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import urllib.request
import urllib.error
import wave

SONGS = {
    'en-us': "the morning sun is shining\nwe walk along the river\nthe birds are singing softly\nwe are going home together",
    'it': "il sole splende nel cielo\ncamminiamo lungo il fiume\nle stelle brillano di notte\ntorniamo a casa insieme"
}


def exercise(url, recordings):
    def send(path, data, expected=200, origin=None):
        raw = isinstance(data, bytes)
        headers = {'Origin': origin or url[:-1],
                   'Content-Type': 'application/octet-stream' if raw else 'application/json'}
        request = urllib.request.Request(url+'api/voice/'+path, headers=headers,
                                         data=data if raw else json.dumps(data).encode())
        try:
            with urllib.request.urlopen(request, timeout=22) as r:
                assert r.status == expected
                return json.load(r)
        except urllib.error.HTTPError as error:
            if error.code != expected:
                raise AssertionError((path, error.code, error.read()[:180])) from error
    for lang,text in SONGS.items():
        plan = dict(text=text,language=lang)
        send('song', plan, 403, 'http://localhost:22')
        assert send('song', plan)['browserStream']
        start = dict(plan,command='start',lineIndex=0)
        session = send('command',start)
        token = session['token'].encode()
        send('command', start, 409)
        send('pcm', bytes(3236), 403)
        send('pcm', token+struct.pack('<I',4)+bytes(3200),409)
        with wave.open(str(recordings/(lang[:2]+'.wav'))) as f:
            assert (f.getframerate(),f.getsampwidth(),f.getnchannels())==(16000,2,1)
            audio = bytes(16000)+f.readframes(f.getnframes())+bytes(32000)
        indices = []
        last_word = 0
        for seq,offset in enumerate(range(0,len(audio),3200)):
            block=audio[offset:offset+3200]
            row=send('pcm',token+struct.pack('<I',seq)+block)
            assert row['audioMs']==(offset+len(block))//32
            assert row['wordIndex']>=last_word
            last_word=row['wordIndex']
            if offset<16000:
                assert last_word==0 and row['confidence']==0
            if not indices or indices[-1]!=row['lineIndex']:
                indices.append(row['lineIndex'])
        assert indices==[0,1,2,3],indices
        send('command',dict(command='hold',token=session['token']))
        send('pcm',token+bytes(3204),409)
        resumed=send('command',dict(start,lineIndex=2))
        send('pcm',token+bytes(3204),403)
        assert send('pcm',resumed['token'].encode()+bytes(3204))['lineIndex']==2
        send('command',dict(command='hold',token=resumed['token']))
        print('PASS',lang,'silence, lyrics',indices,'clock, pause, resume, stale packets')


def main(app, recordings):
    # This profile is created only for automated tests.
    assert (app/'SYNTHETIC-VF-TEST-ONLY').is_file()
    with subprocess.Popen([app/'vf-server-rs','--portable','--port','0'],cwd=app,
            env=dict(os.environ,VF_DESKTOP_SESSION='1'),stdout=subprocess.PIPE,text=True) as server:
        try:
            url=server.stdout.readline().strip().split()[-1]
            assert url.startswith('http://127.0.0.1:')
            exercise(url,recordings)
        finally:
            server.terminate()
            server.wait(5)


if __name__=='__main__':
    main(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
