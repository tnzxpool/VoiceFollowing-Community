"""Stage the same offline Vosk models used by the released Windows application."""
import hashlib
from pathlib import Path
import os
import platform
import shutil
import subprocess
import sys
import tempfile
import zipfile

WINDOWS = "VoiceFollowing-1.1.0-RC3-Windows-x64-r1"
WINDOWS_SHA = "1f31e4fe09c0c9ad99371f684820072ca0409e50b73f083c659118d744196272"
VOSK = {
    "Darwin": ("osx", "0.3.42", "libvosk.dylib",
               "65395f196c9d0583d79949142b25560acaf9c295f36284e18433097f3adb0ea1"),
    "Linux": ("linux-x86_64", "0.3.45", "libvosk.so",
              "bbdc8ed85c43979f6443142889770ea95cbfbc56cffb5c5dcd73afa875c5fbb2"),
}


def checked(url, digest, scratch):
    source = Path(os.environ.get("VF_VOICE_CACHE", scratch)) / url.rsplit("/", 1)[1]
    if not source.exists():
        source = scratch / source.name
        subprocess.run(["curl", "-fsSL", "--retry", "2", "--max-time", "240",
                        "-o", str(source), url], check=True)
    checksum = hashlib.sha256()
    with source.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024*1024), b""):
            checksum.update(chunk)
    if checksum.hexdigest() != digest:
        raise RuntimeError(f"Unexpected checksum for {source.name}")
    return source


def stage(app, system, scratch, prebuilt=None):
    target, version, library, sha = VOSK[system]
    voice = app / "VoiceEngine"
    voice.mkdir()
    windows = checked(
        f"https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc3-r4/{WINDOWS}.zip",
        WINDOWS_SHA, scratch)
    prefix = WINDOWS+"/Programma/VoiceEngine/"
    with zipfile.ZipFile(windows) as z:
        for member in z.namelist():
            if not member.startswith(prefix) or member.endswith("/"):
                continue
            name = member[len(prefix):]
            if not name.startswith(("model/vosk-model-small-it-0.22/",
                                    "model/vosk-model-small-en-us-0.15/")) and name != "THIRD_PARTY_LICENSES/Vosk-Apache-2.0.txt":
                continue
            dest = voice / name
            if not dest.resolve().is_relative_to(voice.resolve()):
                raise ValueError(name)
            dest.parent.mkdir(parents=True, exist_ok=True)
            with z.open(member) as src, dest.open("xb") as out:
                shutil.copyfileobj(src, out)
    for model in ["vosk-model-small-it-0.22", "vosk-model-small-en-us-0.15"]:
        if not (voice / "model" / model / "am/final.mdl").is_file():
            raise RuntimeError(f"Missing {model}")
    if not (voice / "THIRD_PARTY_LICENSES/Vosk-Apache-2.0.txt").is_file():
        raise RuntimeError("Missing Vosk license")
    worker = voice / "vf-voice-stream"
    if prebuilt:
        shutil.copyfile(prebuilt / worker.name, worker)
        shutil.copyfile(prebuilt / library, voice / library)
    else:
        stem = f"vosk-{target}-{version}"
        archive = checked(f"https://github.com/alphacep/vosk-api/releases/download/v{version}/{stem}.zip", sha, scratch)
        with zipfile.ZipFile(archive) as z:
            (voice / library).write_bytes(z.read(stem + "/" + library))
        subprocess.run(["cc", "-O2", "-Icore/include", "core/src/vf_core.c",
                        "desktop/vf_voice_stream.c", "-ldl", "-o", worker], check=True)
    for binary in (worker, voice / library):
        binary.chmod(0o755)
        if system == "Darwin" and not prebuilt:
            subprocess.run(["codesign", "--force", "--sign", "-", binary], check=True)
            subprocess.run(["codesign", "--verify", "--strict", binary], check=True)
    (voice / "NOTICE.txt").write_text(
        f"Vosk API {version} ({target}) — https://github.com/alphacep/vosk-api\n"
        "Vosk small Italian 0.22 and US English 0.15 — https://alphacephei.com/vosk/models\n"
        "Apache License 2.0 — THIRD_PARTY_LICENSES/Vosk-Apache-2.0.txt\n"
        "VoiceFollowing and vf-voice-stream are licensed under GPL-3.0-only.\n",
        encoding="utf-8")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        stage(Path(sys.argv[1]), platform.system(), Path(tmp))
