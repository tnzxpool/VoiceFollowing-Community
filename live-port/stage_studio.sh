#!/bin/bash
set -euo pipefail
dest="$1"
bins="$2"
engines="$3"
mkdir -p "$dest"
p="$dest/Programma"
[[ ! -e "$p" ]] || exit 1
mkdir -p "$p"/{ui/vendor,data,StemBatch/.tools/rust-separator,.runtime} "$dest/Licenze"
printf 'voicefollowing-portable-prototype-v1\n' >"$p/VF-PORTABLE-EXPERIMENTAL"
echo '{"songs":[]}' >"$p/data/catalog.json"
echo '{"setlists":[],"pendingSongs":{}}' >"$p/data/state.json"
cp live-port/VoiceFollowing.command "$dest/"
chmod 755 "$dest/VoiceFollowing.command"
cp "$bins/vf-server-rs" "$p/"
python3 live-port/stage_voice.py "$p"
cp "$bins/stembatch-rs" "$engines/stems-rs" "$p/StemBatch/.tools/"
for name in stem-specialist stem-lyrics;do
 if [[ -f "$engines/$name" ]];then cp "$engines/$name" "$p/StemBatch/.tools/";fi
done
for name in index.html vf-mic-worklet.js styles.css theme-yellow.css songs.css credits.css studio-ux.css setlist-ux.css tracks-ux.css live-ux.css studio-ux.js model-download.css i18n.js text-language.js beat-detector.js model-download.js breakout.js vendor/i18next.min.js vf-wav-range.mjs vf-mp3-source.mjs vf-live-stretch.mjs vf-live-pcm-client.mjs vf-experimental-active-player.mjs vf-active-block-mixer.mjs SignalsmithStretch-patched.mjs favicon.svg;do
 cp "prototypes/vf-portable/$name" "$p/ui/$name"
done
cp prototypes/vf-portable/{SignalsmithStretch.LICENSE.txt,vendor/i18next.LICENSE,LICENZA-UTENTE.txt} rust-port/{LICENSE,THIRD_PARTY.md,DEPENDENCY_LICENSES.md} "$dest/Licenze/"
case "$(uname -s)" in
 Darwin) platform=mac ;;
 Linux) platform=linux ;;
 *) echo "Unsupported Studio host" >&2; exit 2 ;;
esac
{
 printf "globalThis.vfPackagePlatform='%s';\n" "$platform"
 cat prototypes/vf-portable/app.js
} >"$p/ui/app.js"
cp LICENSES/GPL-3.0-only.txt "$dest/LICENSE"
cp live-port/STUDIO.txt prototypes/vf-portable/Manuale.html "$dest/"
python3 live-port/make_demo_set.py "$dest/Quattro-accordi.vfset"
