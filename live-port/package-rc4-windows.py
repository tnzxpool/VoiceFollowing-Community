"""Assemble the Windows RC4 distribution from the published, pinned r9 ZIP.

From the source tree run with Python 3.10+ and -B. Supply --base (original
Windows ZIP), --exe-dir (Cargo release directory), --tempo-dir (approved Rubber Band
Windows files) and --output (new ZIP).
This script never copies a working library or launches the program.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import shutil
import stat
import struct
import zipfile

SOURCE = Path(__file__).absolute().parents[1]
R9_SHA256 = "b6ecf1c05333cb4481f3fbf0f44d04a2e518c53afa211300311f5c41a4e0f940"
R9_NAME = "VoiceFollowing-1.1.0-RC3-Windows-x64-r9"
NAME = "VoiceFollowing-1.1.0-RC4-Windows-x64"
VERSION = "1.1.0 RC4"
TOOLS = "Programma/StemBatch/.tools/"
EXE = ("Programma/vf-server-rs.exe", TOOLS + "vf-lyrics-base.exe", TOOLS + "stembatch-rs.exe")
TEMPO_FILES = {
    "COPYING.txt": "cedd4c1885d75991bf1077cc6e33359103cf04fbc996f20d30ab043d5fc5fcc5",
    "README.txt": "e7a6fc0fd3177e3a166a67e1cb834f6bfdec74c8d8928c71543367558d104ad6",
    "rubberband.exe": "d26d81e20f48ea33070e638f58bdeb6a61ce7f0946d8f2629f30441caa2905d1",
    "sndfile.dll": "4e3bd2de8e1485110eaebef8e1239471f73d608773831c323bf528e05645655e",
}
TEMPO = {TOOLS + "tempo-preview/" + name: digest for name, digest in TEMPO_FILES.items()}
PINNED = {
    "VoiceFollowing.exe": "66f1ada5b82775dab48e6829b7679c467875b2f9e0a7e1062ed589fd78c927d7",
    "Programma/VoiceFollowing.Experimental.exe": "039424f5044863c8f7ff88d29164f792e0210033435dee4c9f9173fa4937be09",
    "Programma/VoiceFollowing.Experimental.dll": "72c735d9bb606e4fa06235decfc7449f110d23d7932e80622d58245d79b1bd74",
    "Programma/VoiceEngine/vf_desktop.exe": "81f74ade2e46a289ded3818ca2e04c4db2a9246b66c5bb80087d9ca3b13c3be2",
    TOOLS + "stems-rs.exe": "2ae89dca6664f2d2992784075fb9e709e29465b3951a22ea6db85bc82a93263b",
    TOOLS + "stem-specialist.exe": "87fa8747f328221a186908bed4321e443d60fbc7d640f3d678ac1ac3588ff3d1",
}
UI = """index.html favicon.svg app.js i18n.js vendor/i18next.min.js
beat-detector.js text-language.js breakout.js styles.css theme-yellow.css songs.css
credits.css model-download.css model-download.js live-ux.css setlist-ux.css
studio-ux.css studio-ux.js tracks-ux.css vf-mic-worklet.js
SignalsmithStretch-patched.mjs vf-active-block-mixer.mjs vf-experimental-active-player.mjs
vf-live-pcm-client.mjs vf-live-stretch.mjs vf-mp3-source.mjs vf-wav-range.mjs""".split()


def need(condition, error):
    if not condition:
        raise ValueError(error)


def safe(path):
    """Refuse redirects, including Windows junctions in parent directories."""
    path = Path(os.path.abspath(path))
    for p in (path, *path.parents):
        try:
            meta = p.lstat()
        except FileNotFoundError:
            continue
        need(not stat.S_ISLNK(meta.st_mode) and not getattr(meta, "st_file_attributes", 0) & 0x400,
             f"Redirected path: {p}")
    return path


def sha(path):
    digest = hashlib.sha256()
    with safe(path).open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def members(archive, root):
    seen = set()
    for item in archive.infolist():
        prefix, sep, rel = item.filename.partition("/")
        need(prefix == root and sep and "\\" not in rel and ":" not in rel,
             f"Unexpected archive path: {item.filename}")
        if not rel:
            continue
        parts = rel.rstrip("/").split("/")
        need(all(p and p not in (".", "..") and not p.endswith((" ", ".")) for p in parts)
             and not stat.S_ISLNK(item.external_attr >> 16), f"Invalid member: {rel}")
        key = "/".join(parts).casefold()
        need(key not in seen, f"Duplicate member: {rel}")
        seen.add(key)
        yield rel, item


def replacements(exe_dir):
    ui = SOURCE / "prototypes/vf-portable"
    server = SOURCE / "experiments/vf-rust-server"
    rels = {"Programma/ui/" + f: ui / f for f in UI}
    rels.update({
        "NOTICE.txt": SOURCE / "NOTICE.txt",
        "Programma/licenze/libsndfile-COPYING.txt": SOURCE / "live-port/libsndfile-COPYING.txt",
        "Programma/licenze/tempo-NOTICE.txt": SOURCE / "live-port/tempo-NOTICE.txt",
        "Manuale.html": ui / "Manuale.html",
        "Note-RC4.txt": SOURCE / "live-port/RC4.txt",
        TOOLS + "vf-complete-scan.py": server / "vf-complete-scan.py",
    })
    if exe_dir:
        rels.update({rel: Path(exe_dir) / PurePosixPath(rel).name for rel in EXE})
    for path in rels.values():
        need(safe(path).stat().st_size > 0, f"Empty file: {path}")
    return rels


def validate_amd64(path):
    with safe(path).open("rb") as f:
        need(f.read(2) == b"MZ", f"Not a Windows executable: {path}")
        f.seek(60)
        f.seek(struct.unpack("<I", f.read(4))[0])
        need(f.read(6) == b"PE\0\0\x64\x86", f"Not a Windows AMD64 executable: {path}")


def package(base, exe_dir, tempo_dir, output):
    base, exe_dir, output = map(safe, (base, exe_dir, output))
    if output.is_dir():
        output = safe(output / (NAME + ".zip"))
    need(output.name == NAME + ".zip", f"Expected output name {NAME}.zip")
    partial = safe(output.with_suffix(".zip.partial"))
    checksum = safe(output.with_suffix(".zip.sha256"))
    need(not any(p.exists() for p in (partial, checksum, output)), "Choose a clean output directory")
    need(sha(base) == R9_SHA256, "The base does not match the published r9 ZIP")
    changed = replacements(exe_dir)
    for rel, signature in TEMPO.items():
        path = safe(tempo_dir / PurePosixPath(rel).name)
        need(sha(path) == signature, f"Bad Rubber Band component: {path.name}")
        changed[rel] = path
    for name in EXE:
        validate_amd64(changed[name])
    with zipfile.ZipFile(base) as old:
        original = dict(members(old, R9_NAME))
        config = json.loads(old.read(original["Programma/portable.json"]))
        need(config["voiceEngine"] == "VoiceEngine" and config["languages"] == ["it", "en-us"],
             "Unexpected r9 voice configuration")
        config["version"] = VERSION
        note = changed["Note-RC4.txt"].read_text("utf-8-sig")
        need("RC4" in note, "Missing RC4 notes")
        readme = (
            f"VoiceFollowing {VERSION} · Windows x64\n\n"
            "1. Estrai lo ZIP in una nuova cartella scrivibile. Conserva quella precedente.\n"
            "2. Avvia VoiceFollowing.exe accanto a Programma. Serve WebView2.\n"
            "3. Per la prova importa Quattro-accordi.vfset da Scalette.\n"
            "4. Per trasferire i tuoi dati esporta un archivio dalla vecchia copia e importalo nella nuova.\n"
            "Consulta Manuale.html per la guida, NOTICE.txt e LICENSE per sorgenti e licenze.\n\n" + note
        )
        inline = {
            "LEGGIMI.txt": readme.encode("utf-8"),
            "Programma/portable.json": (json.dumps(config, ensure_ascii=False) + "\n").encode("utf-8"),
        }
        names = (original.keys() | changed.keys() | inline.keys()) - {"Note-RC3.txt"}
        need(not (PINNED.keys() & (changed.keys() | inline.keys())), "Pinned binary override")
        output.parent.mkdir(parents=True, exist_ok=True)
        with zipfile.ZipFile(partial, "x", compression=zipfile.ZIP_DEFLATED) as out:
            for rel in sorted(names):
                # Fixed source date and ordering keep fresh builds reproducible.
                info = zipfile.ZipInfo(NAME + "/" + rel, (2027, 1, 1, 0, 0, 0))
                info.create_system = 0
                info.external_attr = 0x10 if rel.endswith("/") else 0x20
                if rel.endswith("/"):
                    out.writestr(info, b"")
                    continue
                info.compress_type = zipfile.ZIP_DEFLATED
                if rel in inline:
                    out.writestr(info, inline[rel])
                else:
                    stream = changed[rel].open("rb") if rel in changed else old.open(original[rel])
                    with stream as source, out.open(info, "w") as dest:
                        shutil.copyfileobj(source, dest, length=1024 * 1024)
    with zipfile.ZipFile(partial) as packed:
        current = dict(members(packed, NAME))
        need(current.keys() == names, "Incomplete package")
        for rel, expected in PINNED.items():
            need(hashlib.sha256(packed.read(current[rel])).hexdigest() == expected, f"Changed: {rel}")
        for rel, path in changed.items():
            need(sha(path) == hashlib.sha256(packed.read(current[rel])).hexdigest(), f"Changed input: {rel}")
    digest = sha(partial)
    partial.rename(output)
    with checksum.open("x", encoding="ascii", newline="\n") as f:
        f.write(f"{digest}  {output.name}\n")
    print(f"{digest}  {output.name}")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--base", required=True, type=Path)
    cli.add_argument("--exe-dir", required=True, type=Path)
    cli.add_argument("--tempo-dir", required=True, type=Path)
    cli.add_argument("--output", required=True, type=Path)
    package(**vars(cli.parse_args()))
