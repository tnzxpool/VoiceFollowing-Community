#!/usr/bin/python3 -I
"""Start the verified portable Studio build from a graphical Linux desktop."""
import fcntl
import hashlib
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import tarfile
import tempfile
import time

PAYLOAD = Path("/usr/lib/voicefollowing/studio.tar.gz")
SHA256 = "d45313728247a16fbde90497d49c8d62c0415d388fa6c15fc1319b6347d27d24"
TOP = "VoiceFollowing-1.1.0-RC4-Linux-x86_64"
URL = rb"http://127\.0\.0\.1:[1-9][0-9]{0,4}/"
ITALIAN = (os.getenv("LC_ALL") or os.getenv("LC_MESSAGES") or os.getenv("LANG", "")).startswith("it")


def tr(en, it):
    return it if ITALIAN else en


def problem(message):
    print(message, file=sys.stderr)
    subprocess.run(["/usr/bin/zenity", "--error", "--no-markup",
                    "--title=VoiceFollowing", "--text", message], check=False)


def profile(base):
    target = base / "rc4"
    if not os.path.lexists(target):
        # Unpack only a fixed, verified archive. A failed launch must never
        # replace a musician's existing data, even if its marker is missing.
        with PAYLOAD.open("rb") as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != SHA256:
                raise RuntimeError(tr("Invalid installation. Reinstall the package.",
                                      "Installazione non integra. Reinstalla il pacchetto."))
            stream.seek(0)
            with tempfile.TemporaryDirectory(dir=base, prefix=".setup-") as work:
                with tarfile.open(fileobj=stream, mode="r:gz") as pkg:
                    pkg.extractall(work, filter="data")
                staged = Path(work) / TOP
                (staged / ".package-sha256").write_text(SHA256)
                staged.rename(target)
    marker = target / ".package-sha256"
    if (target.is_symlink() or not marker.is_file() or marker.read_text() != SHA256
            or not (target / "Programma/vf-server-rs").is_file()):
        raise RuntimeError(tr("Unrecognized profile. Your files were left untouched.",
                              "Profilo non riconosciuto. I tuoi file sono rimasti intatti."))
    return target


def desktop_open(value):
    # This application runs locally. Do not mark the URL as an executable.
    result = subprocess.Popen(["/usr/bin/xdg-open", str(value)], start_new_session=True)
    try:
        result.wait(timeout=2)
    except subprocess.TimeoutExpired:
        # Some desktop handlers wait until the entire browser exits.
        return
    if result.returncode:
        raise RuntimeError(tr("Could not open the default application. Check your desktop settings.",
                              "Impossibile aprire l'app predefinita. Controlla le impostazioni del desktop."))


def reopen(handle, base, show_files):
    for _ in range(300):
        if show_files and (base / "rc4/Manuale.html").is_file():
            desktop_open(base / "rc4")
            return
        state = os.pread(handle, 128, 0).split()
        if len(state) == 2 and state[0].isdigit() and re.fullmatch(URL, state[1]):
            try:
                running = Path(os.readlink(f"/proc/{int(state[0])}/exe"))
                if running == base / "rc4/Programma/vf-server-rs":
                    desktop_open(state[1].decode("ascii"))
                    return
            except FileNotFoundError:
                pass
        try:
            fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            time.sleep(.1)
        else:
            return False
    raise RuntimeError(tr("Studio is busy. Try again shortly.",
                          "Studio è occupato. Riprova tra poco."))


def run_studio(program, handle):
    tools = program / "StemBatch/.tools"
    tmp = program / ".runtime/tmp"
    for folder in (tmp, program / ".runtime/cache", tools / "rust-separator"):
        folder.mkdir(parents=True, exist_ok=True)
    for tool in ("ffmpeg", "ffprobe"):
        # Refresh the local tools on system updates. The portable engine
        # expects ordinary executables rather than symlinks.
        installed = Path("/usr/bin") / tool
        dest = tools / tool
        if not dest.is_file() or dest.is_symlink() or dest.stat().st_mtime_ns != installed.stat().st_mtime_ns:
            with tempfile.TemporaryDirectory(dir=tools) as work:
                copy = Path(work) / tool
                shutil.copy2(installed, copy)
                copy.replace(dest)
    env = dict(os.environ, TMPDIR=str(tmp), VF_DESKTOP_SESSION="1")
    with tempfile.TemporaryFile(dir=tmp) as log:
        proc = subprocess.Popen([str(program / "vf-server-rs"), "--portable",
                                 "--enable-original-import", "--enable-archive-import", "--port", "0"],
                                cwd=program, env=env, stdout=log, stderr=log)
        try:
            for _ in range(300):
                if proc.poll() is not None:
                    break
                message = os.pread(log.fileno(), 65536, 0)
                hit = re.search(rb"(?m)^Experimental Rust server: (" + URL + rb")$", message)
                if hit:
                    url = hit.group(1)
                    os.pwrite(handle, str(proc.pid).encode() + b" " + url, 0)
                    desktop_open(url.decode("ascii"))
                    if proc.wait() != 0:
                        raise RuntimeError(tr("Studio stopped unexpectedly.", "Studio si è fermato inaspettatamente."))
                    return
                time.sleep(.1)
            raise RuntimeError(tr("Could not start Studio. Check free space and folder permissions.",
                                  "Studio non parte. Controlla spazio libero e permessi della cartella."))
        finally:
            os.ftruncate(handle, 0)
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(5)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()


def main():
    os.umask(0o077)
    if os.geteuid() == 0:
        raise RuntimeError(tr("Open VoiceFollowing as your desktop user.",
                              "Apri VoiceFollowing con il tuo utente del desktop."))
    location = Path(os.getenv("XDG_DATA_HOME", ""))
    if not location.is_absolute():
        location = Path.home() / ".local/share"
    base = location.resolve() / "voicefollowing"
    base.mkdir(mode=0o700, parents=True, exist_ok=True)
    if base.is_symlink() or base.stat().st_uid != os.getuid() or base.stat().st_mode & 0o022:
        raise RuntimeError(tr("Use a private profile directory.", "Usa una cartella personale privata."))
    files = sys.argv[1:] == ["--files"]
    with open(base / ".rc4-session", "a+b",
              opener=lambda p, flags: os.open(p, flags | os.O_NOFOLLOW, 0o600)) as lock:
        fd = lock.fileno()
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            if reopen(fd, base, files) is not False:
                return
        os.ftruncate(fd, 0)
        target = profile(base)
        if files:
            desktop_open(target)
            return
        run_studio(target / "Programma", fd)


def stop(*_):
    raise SystemExit(0)


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGHUP, stop)
    try:
        main()
    except (OSError, RuntimeError, tarfile.TarError, subprocess.SubprocessError) as error:
        problem(str(error))
        sys.exit(1)
