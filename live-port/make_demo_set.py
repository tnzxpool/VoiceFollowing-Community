"""Build the eight-second rehearsal set with synthesized audio only."""
import io
import json
import math
import struct
import sys
import wave
import zipfile


def recording():
    buf = io.BytesIO()
    with wave.open(buf, "wb") as stream:
        stream.setparams((1, 2, 44100, 0, "NONE", "not compressed"))
        for notes in [(48, 52, 55), (45, 48, 52), (41, 45, 48), (43, 47, 50)]:
            hz = [440 * 2 ** ((m - 69) / 12) for m in notes]
            block = bytearray()
            for i in range(88200):
                t = i / 44100
                envelope = min(t * 100, (2 - t) * 50, 1) * (.35 + .65 * math.exp(-3 * (t % .5)))
                value = sum(math.sin(t * 2 * math.pi * f) + .4 * math.sin(t * 4 * math.pi * f) for f in hz)
                block.extend(struct.pack("<h", int(3700 * envelope * value)))
            stream.writeframes(block)
    return buf.getvalue()


def build(path):
    song_id = "0123456789abcdef"
    prefix = f"songs/{song_id}/"
    manifest = {
        "schema": "voicefollowing-setlist-v2", "title": "Prova VF",
        "exportedAt": "2026-12-14T22:51:01Z",
        "entries": [{
            "songId": song_id, "levels": {"piano": 63}, "base": True,
            "key": 0, "speed": 1.0, "voiceLanguage": "auto",
            "click": {"enabled": False, "bpm": 120, "auto": False, "continuous": False,
                      "detected": False, "offset": 0, "volume": 35},
        }],
        "songs": [{
            "id": song_id, "title": "Quattro accordi", "artist": "Voice Following",
            "audioFormat": "wav", "duration": 8, "audioReview": None, "textStatus": None,
            "tracks": [{"format": "wav", "id": "piano", "label": "Piano"}],
        }],
    }
    chart = {
        "schema": "vf-chords-v1", "status": "ready", "analyzer": "demo",
        "updatedAt": manifest["exportedAt"],
        "events": [{"start": i * 2, "end": i * 2 + 2, "label": label, "reviewed": True}
                   for i, label in enumerate(["C", "Am", "F", "G"])],
    }
    audio = recording()
    with zipfile.ZipFile(path, "x", compression=zipfile.ZIP_STORED) as archive:
        archive.writestr("manifest.json", json.dumps(manifest))
        archive.writestr(prefix + "audio.wav", audio)
        archive.writestr(prefix + "stems/piano.wav", audio)
        archive.writestr(prefix + "lyrics.txt", "Suona con me\nVieni qui")
        archive.writestr(prefix + "lyrics.lrc", "[00:00.10]Suona con me\n[00:04.00]Vieni qui")
        archive.writestr(prefix + "lyrics.chordpro", "{title: Quattro accordi}\n[C]Suona con [Am]me\n[F]Vieni [G]qui")
        archive.writestr(prefix + "chords.json", json.dumps(chart))


if __name__ == "__main__":
    build(sys.argv[1])
