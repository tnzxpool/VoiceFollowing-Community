"""Exercise the actual installed menu entry, using a local URL recorder."""
from pathlib import Path
import json
import os
import re
import subprocess as sp
import tempfile
import time
from urllib.request import urlopen, Request

def desktop_test(home):
    # This profile is isolated to the ephemeral runner. Redirect the default
    # handler locally, and open a real Chrome window per activation.
    capture = home / "links"
    handler = home / "test-browser"
    handler.write_text('#!/bin/sh\nprintf "%s\\n" "$1" >> "$VF_RECORD"\n'
                       'exec google-chrome --user-data-dir="$VF_CHROME" --no-first-run '
                       '--no-default-browser-check --new-window "$1"\n')
    handler.chmod(0o755)
    data = home / "Musica di prova"
    handlers = data / "applications"
    handlers.mkdir(parents=True)
    (handlers / "vf-test-browser.desktop").write_text(
        "[Desktop Entry]\nType=Application\nName=Test Browser\nExec=" + str(handler) +
        " %u\nTerminal=false\nMimeType=x-scheme-handler/http;x-scheme-handler/https;text/html;\n")
    config = home / "config"
    config.mkdir()
    (config/"mimeapps.list").write_text("[Default Applications]\n" + "".join(
        k + "=vf-test-browser.desktop;\n" for k in ("x-scheme-handler/http","x-scheme-handler/https","text/html")))
    env = dict(os.environ, XDG_CURRENT_DESKTOP="GNOME", XDG_DATA_HOME=str(data),
               XDG_CONFIG_HOME=str(config), XDG_CACHE_HOME=str(home / "cache"),
               BROWSER=str(handler), VF_RECORD=str(capture), VF_CHROME=str(home/"chrome"),
               NO_AT_BRIDGE="1")
    env.pop("DESKTOP_SESSION", None)
    root = data / "voicefollowing/rc4"
    desktop = Path("/usr/share/applications/voicefollowing.desktop")
    assert desktop.is_file() and "Terminal=false" in desktop.read_text()
    assert Path("/usr/share/icons/hicolor/scalable/apps/voicefollowing.svg").is_file()
    assert not root.exists()

    def launch(count):
        sp.run(["gtk-launch", "voicefollowing"], env=env, check=True, timeout=15)
        for _ in range(160):
            if capture.exists():
                lines = capture.read_text().splitlines()
                if len(lines) >= count:
                    assert len(lines) == count
                    url = lines[-1]
                    assert re.fullmatch(r"http://127\.0\.0\.1:\d+/", url)
                    visible = sp.run(["xdotool","search","--onlyvisible","--name","VoiceFollowing"],
                                     stdout=sp.PIPE, check=False).stdout.splitlines()
                    if len(visible) >= count:
                        print("PASS Chrome window", count, flush=True)
                        return url
            time.sleep(.2)
        print("Profile/session/URL", root.exists(), (data/ "voicefollowing/.rc4-session").exists(),
              len(capture.read_text().splitlines()) if capture.exists() else 0)
        sp.run(["xdotool","search","--onlyvisible","--name",".","getwindowname","%@"], check=False)
        raise AssertionError("Desktop did not show the requested Studio window")

    def read(base, path):
        with urlopen(base + path, timeout=10) as r:
            return r.read()

    def quit_app(base):
        with urlopen(Request(base+"api/session/exit", data=b"",
                             headers={"Origin":base[:-1],"X-VF-Exit":"desktop"}), timeout=10):
            pass
        for _ in range(150):
            if not (data / "voicefollowing/.rc4-session").read_bytes():
                break
            time.sleep(.1)
        else:
            raise AssertionError("Studio did not exit")

    url = launch(1)
    try:
        state = json.loads(read(url, "api/state"))
        assert state["app"]["version"] == "1.1.0 RC4"
        assert not state["library"] and not state["setlists"] and not state["jobs"]
        assert all(state["capabilities"][k] for k in ("trackPeaks","tempoLive","tempoPreview","beatMap"))
        assert len(state["studioProfiles"]) == 35 and all(p["engineReady"] for p in state["studioProfiles"])
        assert b"vfPackagePlatform" in read(url, "app.js") and b"/app.js" in read(url,"")
        assert (root / "Manuale.html").stat().st_size and (root / "Quattro-accordi.vfset").stat().st_size
        assert launch(2) == url
        print("PASS menu launch, empty library, tempo, 35 profiles, second click reopens running Studio")
        sentinel = root / "Programma/data/keep-test.txt"
        sentinel.write_text("test")
        inode = (root / "Programma/vf-server-rs").stat().st_ino
    finally:
        quit_app(url)
    url = launch(3)
    try:
        assert json.loads(read(url, "api/state"))["app"]["version"] == "1.1.0 RC4"
        assert sentinel.read_text() == "test" and (root / "Programma/vf-server-rs").stat().st_ino == inode
        print("PASS graceful exit and relaunch, profile preserved")
    finally:
        quit_app(url)

desktop_test(Path(tempfile.mkdtemp(dir=os.environ["RUNNER_TEMP"])))
