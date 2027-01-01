"""Verify the RC4 Windows ZIP and smoke-test its Rust server on loopback.

Use with -B and --zip <archive> --qa <empty test directory>. Pass --exe-dir
<release directory> to require all three binaries to match the local build.
The QA folder retains the manifest, extracted application, log and result.
No browser, real library, model download or online lookup is used.
"""
import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import re
import runpy
import shutil
import subprocess
import sys
import time
import zipfile

sys.dont_write_bytecode = True
pkg = runpy.run_path(str(Path(__file__).with_name("package-rc4-windows.py")))
safe, need, sha = (pkg[k] for k in ("safe", "need", "sha"))
NAME, VERSION = pkg["NAME"], pkg["VERSION"]


def save(path, data):
    with safe(path).open("x", encoding="utf-8") as f:
        json.dump(data, f, ensure_ascii=False, indent=2)
        f.write("\n")


def extract(archive, qa, exe_dir):
    need(archive.name == NAME + ".zip", "Unexpected archive name")
    digest = sha(archive)
    sidecar = safe(archive.with_suffix(".zip.sha256")).read_text(encoding="ascii").strip()
    need(sidecar == digest + "  " + archive.name, "Incorrect local ZIP checksum")
    need(not qa.exists() or (qa.is_dir() and not any(qa.iterdir())), "QA directory must be empty")
    qa.mkdir(exist_ok=True, parents=True)
    expected = pkg["replacements"](exe_dir)
    with zipfile.ZipFile(archive) as z:
        files = dict(pkg["members"](z, NAME))
        required = set(expected) | set(pkg["EXE"]) | set(pkg["PINNED"]) | set(pkg["TEMPO"]) | {
            "LICENSE", "Quattro-accordi.vfset", "LEGGIMI.txt", "Programma/VF-PORTABLE-EXPERIMENTAL",
            "Programma/data/catalog.json", "Programma/data/state.json", "Programma/portable.json",
            "Programma/ui/vendor/i18next.LICENSE", pkg["TOOLS"] + "VFWhisper.dll",
        }
        need(not required.difference(files), f"Missing: {required.difference(files)}")
        need("Note-RC3.txt" not in files and pkg["TOOLS"]+"vf-violin.py" not in files,
             "Unexpected old or development-only file")
        for rel, item in files.items():
            if item.is_dir():
                continue
            need(not rel.startswith(("Programma/.runtime/", "Programma/StemBatch/.runtime/",
                                     "Programma/StemBatch/collections/", pkg["TOOLS"]+"rust-separator/")),
                 f"Unexpected profile entry: {rel}")
            if rel.startswith("Programma/data/"):
                need(rel in ("Programma/data/catalog.json", "Programma/data/state.json"),
                     f"Unexpected private data: {rel}")
        need(json.loads(z.read(files["Programma/data/catalog.json"])) == {"songs":[]}, "Dirty catalog")
        need(json.loads(z.read(files["Programma/data/state.json"])) == {"setlists":[], "pendingSongs":{}},
             "Dirty state")
        cfg = json.loads(z.read(files["Programma/portable.json"]))
        need(cfg["version"] == VERSION and cfg["voiceEngine"] == "VoiceEngine"
             and cfg["languages"] == ["it", "en-us"], "Wrong portable settings")
        size = sum(item.file_size for item in files.values())
        need(size <= 900 * 1024**2 and shutil.disk_usage(qa).free > size + 64 * 1024**2,
             "Unexpected package size or not enough room for the test")
        save(qa/"windows-inventory.json", {"sha256":digest, "folder":NAME, "entries":{
            rel: {"bytes":i.file_size, "crc32":f"{i.CRC:08x}"} for rel, i in files.items()}})
        folder = qa / NAME
        folder.mkdir()
        for rel, item in files.items():
            dest = safe(folder / rel)
            need(dest.is_relative_to(folder), "Path outside QA")
            if item.is_dir():
                dest.mkdir(parents=True, exist_ok=True)
            else:
                dest.parent.mkdir(parents=True, exist_ok=True)
                # Reading through ZipExtFile verifies CRC of every member.
                with z.open(item) as src, dest.open("xb") as out:
                    shutil.copyfileobj(src, out, length=1024 * 1024)
    for rel, signature in (pkg["PINNED"] | pkg["TEMPO"]).items():
        need(sha(folder/rel) == signature, f"Original binary changed: {rel}")
    for rel, path in expected.items():
        need(sha(folder/rel) == sha(path), f"Does not match local source: {rel}")
    for rel in pkg["EXE"]:
        pkg["validate_amd64"](folder / rel)
    return folder/"Programma", {"archive_sha256":digest, "archive_entries":len(files),
                                "compiled_exe_match_checked":bool(exe_dir)}


def fetch(port, path):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=15)
    try:
        conn.request("GET", "/" + path)
        response = conn.getresponse()
        need(response.status == 200, f"HTTP {response.status} for /{path}")
        return response.read()
    finally:
        conn.close()


def smoke(app, qa):
    flags = getattr(subprocess, "CREATE_NO_WINDOW", 0)
    env = {k:v for k,v in os.environ.items() if not k.upper().startswith("VF_")}
    tmp = qa / "temp"
    tmp.mkdir()
    for name in ("TEMP", "TMP", "TMPDIR", "XDG_CACHE_HOME", "PYTHONPYCACHEPREFIX", "npm_config_cache"):
        env[name] = str(tmp)
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    worker = app/"StemBatch/.tools/stembatch-rs.exe"
    test = subprocess.run([worker, "model-readiness", app/"StemBatch"], cwd=app, env=env,
                          capture_output=True, timeout=20, creationflags=flags, check=True)
    ready = json.loads(test.stdout)["profiles"]
    need(len(ready) == 37 and all(p["engineReady"] for p in ready), "Worker readiness failed")
    rubber = app/"StemBatch/.tools/tempo-preview/rubberband.exe"
    rb = subprocess.run([rubber, "--version"], cwd=app, env=env, capture_output=True,
                        timeout=15, creationflags=flags, check=True)
    need(b"4.0.0" in rb.stdout + rb.stderr, "Rubber Band unavailable")
    log = qa/"windows-server.log"
    with log.open("xb") as logs:
        server = subprocess.Popen([app/"vf-server-rs.exe", "--portable", "--port", "0"],
                                  cwd=app, env=env, stdin=subprocess.DEVNULL, stdout=logs,
                                  stderr=subprocess.STDOUT, creationflags=flags)
        try:
            deadline = time.monotonic() + 40
            while time.monotonic() < deadline and server.poll() is None:
                addr = re.search(rb"http://127\.0\.0\.1:(\d{1,5})/", log.read_bytes())
                if addr:
                    port = int(addr.group(1))
                    break
                time.sleep(.15)
            else:
                raise RuntimeError(f"Server failed to start, see {log}")
            state = json.loads(fetch(port, "api/state"))
            need(state["app"]["version"] == VERSION, "Wrong runtime version")
            need(state["library"] == [] and state["setlists"] == [] and state["jobs"] == [],
                 "Server did not start with the empty test profile")
            json.loads(fetch(port, "api/jobs"))
            caps = state["capabilities"]
            for cap in ("tempoLive", "tempoPreview", "trackPeaks", "trackRecalculate", "lyricsAlign"):
                need(caps.get(cap) is True, f"Missing feature: {cap}")
            profiles = state["studioProfiles"]
            ids = {p["id"] for p in profiles}
            filters = caps["studioFilters"]
            need(len(ids) == len(profiles) == 35 and all(p["engineReady"] for p in profiles),
                 "Specialist engines or profiles missing")
            need(ids == {m for _,_,m in filters if m.startswith("studio-")}, "Filter mismatch")
            need(["other", "violin", "studio-violin"] in filters, "Missing violin extraction")
            need(["other", "organ", "studio-organ"] in filters, "Missing organ extraction")
            models = json.loads(fetch(port, "api/model-status"))
            local = {p["id"]:p for p in models["localProfiles"]}
            need({"cpu5","cpu6","whisper-base-q5"} | ids <= local.keys(), "Missing model options")
            for key in ("cpu5", "cpu6", "studio-violin", "whisper-base-q5"):
                p = local[key]
                need(p["engineReady"] and not p["available"] and p["download"]["status"] == "idle"
                     and p["download"]["totalBytes"] > 0, f"Unexpected readiness: {key}")
            need(fetch(port, "") == (app/"ui/index.html").read_bytes(), "Home page mismatch")
            for rel in pkg["UI"]:
                need(fetch(port, rel) == (app/"ui"/rel).read_bytes(), f"Wrong deployed UI: {rel}")
            need(server.poll() is None, "Test server exited")
            return {"version":VERSION, "empty_library":True, "ui_assets":len(pkg["UI"]),
                    "studio_profiles":len(ids), "studio_filters":len(filters),
                    "tempo_live":caps["tempoLive"], "complete_scan":caps.get("completeScan"),
                    "downloads_started":False, "smoke":"worker readiness, Rubber Band 4.0.0 and isolated server loopback"}
        finally:
            if server.poll() is None:
                server.terminate()
            server.wait(timeout=10)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--zip", required=True, type=Path)
    cli.add_argument("--qa", required=True, type=Path)
    cli.add_argument("--exe-dir", type=Path)
    args = cli.parse_args()
    qa_root = safe(args.qa)
    app_dir, report = extract(safe(args.zip), qa_root, args.exe_dir)
    report.update(smoke(app_dir, qa_root))
    save(qa_root/"windows-report.json", report)
    print(json.dumps(report, indent=2))
