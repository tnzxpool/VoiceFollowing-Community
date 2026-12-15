#!/bin/bash
set -euo pipefail
umask 077
cd "$(dirname "$0")/Programma"
tools=StemBatch/.tools
export PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"
if [[ "$(uname -s)" == Darwin ]]; then
  fail() {
    echo "$1" >&2
    /usr/bin/osascript -e 'on run argv' -e 'display alert "VoiceFollowing Studio" message (item 1 of argv) as warning' -e 'end run' "$1" >/dev/null 2>&1 || true
    exit 1
  }
  for f in vf-server-rs "$tools/stembatch-rs" "$tools/stems-rs" "$tools/stem-specialist" "$tools/libonnxruntime.dylib"; do
    [[ -s "$f" ]] || fail "Pacchetto incompleto. Estrai di nuovo tutto lo ZIP con Utility Compressione."
  done
  [[ -w "$tools" && -w . ]] || fail "Sposta la cartella di Studio in una posizione scrivibile sul Mac."
  case "$(uname -m)" in
    arm64) cpu=arm64; size=39 ;;
    x86_64) cpu=x64; size=50 ;;
    *) fail "Questo processore non è supportato." ;;
  esac
  work="$(mktemp -d "$PWD/$tools/.setup.XXXXXX")" || fail "Non riesco a preparare la cartella di Studio."
  tidy() {
    rm -f "$work/ffmpeg" "$work/ffprobe" "$work/tool.gz"
    rmdir "$work" 2>/dev/null || true
  }
  trap tidy EXIT
  trap 'exit 1' INT TERM HUP
  missing=()
  for t in ffmpeg ffprobe; do
    if [[ -x "$tools/$t" ]] && "$tools/$t" -version >/dev/null 2>&1; then continue; fi
    for dir in /opt/homebrew/bin /usr/local/bin /opt/local/bin; do
      if [[ -x "$dir/$t" ]] && "$dir/$t" -version >/dev/null 2>&1; then
        cp -L "$dir/$t" "$work/$t" && "$work/$t" -version >/dev/null 2>&1 && break
        rm -f "$work/$t"
      fi
    done
    [[ -x "$work/$t" ]] || missing+=("$t")
  done
  if (( ${#missing[@]} )); then
    if (( ${#missing[@]} == 1 )); then size=$((size/2+1)); fi
    /usr/bin/osascript -e 'on run argv' -e 'display dialog (item 1 of argv) buttons {"Annulla","Scarica"} default button "Scarica" cancel button "Annulla" with title "VoiceFollowing Studio"' -e 'end run' "Servono ${missing[*]} per leggere i brani. Scaricare circa $size MB da GitHub (eugeneware/ffmpeg-static b6.1.1)? I file restano nella cartella di Studio." >/dev/null || exit 0
    for t in "${missing[@]}"; do
      case "$t-$cpu" in
        ffmpeg-arm64) packed=8923876afa8db5585022d7860ec7e589af192f441c56793971276d450ed3bbfa; plain=a90e3db6a3fd35f6074b013f948b1aa45b31c6375489d39e572bea3f18336584 ;;
        ffprobe-arm64) packed=d986a8ec7b030899fe66a8a288ed809a3543338705a3ce178cfb85869c5d80be; plain=bb2db6f5d8cef919da12fbf592119a987202a8c060a886f3cab091f9cab90b64 ;;
        ffmpeg-x64) packed=929b375c1182d956c51f7ac25e0b2b0411fb01f6f407aa15c9758efeb4242106; plain=ebdddc936f61e14049a2d4b549a412b8a40deeff6540e58a9f2a2da9e6b18894 ;;
        ffprobe-x64) packed=d4da574d6e2e197bd259b47d69cf262df9e312af24ad960444f6d806d3d4c186; plain=fa3add0ce901f7241abe0dfc0155d958fc834aca3f8ce61f87cc712ae669c1e0 ;;
        *) fail "Versione audio non disponibile." ;;
      esac
      echo "Scarico $t per $cpu…"
      /usr/bin/curl --proto '=https' --proto-redir '=https' -fL --connect-timeout 15 --max-time 300 --retry 2 -o "$work/tool.gz" "https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1/$t-darwin-$cpu.gz" || fail "Download di $t interrotto. Verifica la rete e riprova."
      [[ "$(shasum -a 256 < "$work/tool.gz" | cut -d' ' -f1)" == "$packed" ]] || fail "Il download di $t non è integro. Riprova."
      /usr/bin/gzip -dc "$work/tool.gz" >"$work/$t" || fail "Estrazione di $t non riuscita. Controlla lo spazio libero."
      [[ "$(shasum -a 256 < "$work/$t" | cut -d' ' -f1)" == "$plain" ]] || fail "Verifica di $t non riuscita."
      chmod 755 "$work/$t"
      "$work/$t" -version >/dev/null 2>&1 || fail "$t non si avvia. Verifica la compatibilità e gli avvisi di macOS."
    done
  fi
  for t in ffmpeg ffprobe; do
    if [[ -f "$work/$t" ]]; then mv -f "$work/$t" "$tools/$t" || fail "Impossibile salvare $t."; fi
  done
  tidy
  trap - EXIT INT TERM HUP
else
  for t in ffmpeg ffprobe; do
    if [[ ! -x "$tools/$t" ]]; then
      path=$(command -v "$t") || { echo "Installa FFmpeg con ffprobe e riapri VoiceFollowing."; exit 1; }
      cp -L "$path" "$tools/.$t-$$"
      mv "$tools/.$t-$$" "$tools/$t"
    fi
  done
fi
mkdir -p .runtime/tmp .runtime/cache "$tools/rust-separator"
export TMPDIR="$PWD/.runtime/tmp"
log=$(mktemp "$TMPDIR/server.XXXXXX")
VF_DESKTOP_SESSION=1 ./vf-server-rs --portable --enable-original-import --enable-archive-import --port 0 >"$log" &
pid=$!
cleanup(){ kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; rm -f "$log"; }
trap cleanup EXIT
trap 'exit 0' INT TERM HUP
for ((i=0;i<300;i++)); do
  kill -0 "$pid" 2>/dev/null || exit 1
  url=$(sed -nE 's#^Experimental Rust server: (http://127\.0\.0\.1:[0-9]+/)$#\1#p' "$log")
  if [[ -n "$url" ]]; then break; fi
  sleep .1
done
[[ -n "$url" ]] || { echo "Server non disponibile";exit 1; }
echo "VoiceFollowing Studio   $url"
echo "Per chiudere scegli File > Esci. Se la scheda è già chiusa, premi Ctrl+C."
if [[ "$(uname)" == Darwin ]];then open "$url";else xdg-open "$url" || true;fi
wait "$pid"
