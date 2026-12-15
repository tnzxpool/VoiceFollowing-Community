# Provenienza, licenze e avvisi per la distribuzione

Audit del 2026-12-08. La licenza MIT in `LICENSE` copre il codice proprio di
`rust-port`, non i programmi richiamati, le crate scaricate da Cargo, i pesi
o i media dell'utente. Il set di file destinato al repository sorgente esclude
binari esterni, modelli, musica e testi acquisiti; `.runtime` e `.target`
locali sono ignorati. Pubblicare il solo sorgente e distribuire una cartella
eseguibile sono operazioni distinte.

## Sorgente Rust

`Cargo.toml` dichiara dodici dipendenze dirette: `serde_json`, `csv`,
`html-escape`, `unicode-casefold`, `unicode-normalization`, `chrono`, `ureq`,
`sha2`, `base64`, `rsa`, `sha2_010` e `zip` (registrazione e staging
degli aggiornamenti). `rand` e' solo dipendenza dei test sintetici.
`Cargo.lock` ne fissa le versioni. Il comando
`cargo metadata --locked --offline --filter-platform x86_64-pc-windows-msvc`
trova 87 pacchetti di
terzi raggiungibili nel grafo delle dipendenze normali Windows. Le licenze
dichiarate per 141 pacchetti di terzi nel lockfile, su tutte le piattaforme,
sono in
[DEPENDENCY_LICENSES.md](DEPENDENCY_LICENSES.md). Per il target Windows
compaiono, tra le altre, `Unicode-3.0` assieme a MIT/Apache-2.0 in
`unicode-normalization`, `CDLA-Permissive-2.0` in `webpki-root-certs` e
`Apache-2.0 OR BSL-1.0` in `ryu`. I manifest non sostituiscono i testi di
licenza e gli avvisi del build effettivamente distribuito. `ureq` usa
`native-tls`/Schannel nel grafo Windows; la presenza di OpenSSL per altri
target nel lockfile non dimostra che sia collegato al binario Windows.

Il motore sorgente nella cartella sorella `rust-stem-separator` contiene
`vendor/demucs-onnx`, derivato dal commit
`757ab9face37c20edd2e08ac82410da82320763b` di HRSadeghi, con
`UPSTREAM.md` e la licenza MIT originale. Quel sorgente vendorizzato non e'
parte della crate `rust-port`; entra in un'eventuale distribuzione che
includa anche la cartella sorella. Vedere
[`rust-stem-separator/THIRD_PARTY.md`](../rust-stem-separator/THIRD_PARTY.md).

## Programmi e runtime richiesti

| Componente | Uso effettivo | Stato di licenza e distribuzione |
| --- | --- | --- |
| `stems-rs.exe` | Inferenza CPU e sette MP3 nel percorso predefinito | Sorgente MIT nella cartella sorella, binario non incluso qui; comprende la dipendenza vendorizzata MIT e `ort`. Preparare avvisi delle crate e dei componenti nativi per il build binario. |
| FFmpeg e FFprobe | Decodifica del contenitore e codifica MP3; anche percorso WAV legacy | Non inclusi. La licenza dipende dalle opzioni del binario scelto e dalle librerie incluse. I due eseguibili di prova Gyan 9.1 sono statici con `--enable-gpl --enable-version3 --enable-libmp3lame`: il distributore li dichiara **GPLv3**, non MIT. |
| ONNX Runtime | Inferenza nativa tramite la crate `ort` del separatore | Codice Microsoft MIT, con `ThirdPartyNotices.txt`. La dipendenza vendorizzata abilita `ort = 2.0.0-rc.13` con `download-binaries`: il build puo' procurarsi un runtime esterno. Il binario ORT preciso e il suo collegamento devono essere inventariati prima di distribuirlo. |
| yt-dlp | Ricerca, playlist e acquisizione nei comandi CLI storici | Escluso dal pacchetto portatile 1.0.15. Il sorgente è Unlicense. I binari PyInstaller, tra cui il tipico `yt-dlp.exe` Windows, contengono componenti GPLv3+. |
| Telluride 51 | Porzioni del sorgente per leggere il JSON della pagina e richiedere il flusso ordinario del lettore, integrate in-process nella pipeline del singolo video | Sorgente FrostWire LLC, MIT. L'avviso originale è in `TELLURIDE-MIT.txt`. Resta una parte del runner Rust, senza CLI Telluride o motore JavaScript. Valutazione e limiti in `YOUTUBE_NATIVE_EVAL.md`. |
| `demucs-onnx.exe` | Solo separazione WAV legacy con `--legacy-wav` | Non incluso; verificare build e attribuzioni separatamente se mantenuto nel pacchetto. |
| `VoiceEngine/vf_desktop.exe`, librerie e modelli Vosk | Motore esterno di cattura e riconoscimento vocale per il broker Rust | Non inclusi nel sorgente `rust-port`. Licenze del binario, di `libvosk.dll`, delle altre librerie e dei due modelli linguistici da inventariare per la distribuzione finale; i test Rust non li hanno avviati. |
| `htdemucs_6s.onnx` e sidecar JSON | Pesi e metadati di sei stem | Non inclusi e download automatico disabilitato. Licenza d'uso e ridistribuzione dei pesi irrisolta; la MIT del codice non si estende al checkpoint. |
| Audio e testi | Dati dell'utente | Non inclusi; nessun file privato deve essere pubblicato. |

La prova isolata usa FFmpeg `9.1-essentials_build-www.gyan.dev`; l'output
locale di `ffmpeg -version` include `--enable-gpl --enable-version3
--enable-static`. SHA-256 dei binari di prova: `ffmpeg.exe`
`ed8f66cb877087a96f5bbb40a2944f0e764f2ad8870d5cb647360d912e62bc07`,
`ffprobe.exe`
`df0199f606faa88e9ad192732a7c3987acfb647663534c297772e17730611a08`.
Questi hash identificano la prova, non scelgono una build per la release.
Per un pacchetto con FFmpeg e yt-dlp occorrono i testi di licenza,
attribuzioni, fonti corrispondenti e informazioni di build richieste dalle
rispettive condizioni. La separazione in processi non autorizza a
presentare quei binari come MIT.

Per ONNX Runtime, la [licenza MIT](https://github.com/microsoft/onnxruntime/blob/main/LICENSE)
richiede di conservare copyright e testo; il progetto pubblica anche
[ThirdPartyNotices.txt](https://github.com/microsoft/onnxruntime/blob/main/ThirdPartyNotices.txt).
Il file degli avvisi va abbinato alla versione e alla configurazione del
runtime realmente distribuito. Un NOTICE completo per una release binaria
di VoiceFollowing non e' ancora preparato.

## Pesi: permessi non chiariti

Il checkpoint di prova `htdemucs_6s.onnx` deriva dalla revisione Hugging Face
`9128f6e`; SHA-256
`8bf891f10eb208f6fd945f427c8e348ddddef38069d47b8afb7d4aabc24bc15f`.
Sidecar JSON di prova SHA-256
`c770b3a2c1583b555f6da293c753547bab5e52d3995432ea50ec72bab510bcb0`.
Il pin non conferisce diritti. La [scheda Hugging Face](https://huggingface.co/HRSadeghi/demucs-onnx)
mostra metadati MIT, ma nel testo indica i pesi v3/v4 come non commerciali;
il [README del convertitore](https://github.com/HRSadeghi/demucs-onnx)
li descrive MIT. Lo [sviluppatore Demucs](https://github.com/facebookresearch/demucs/issues/327)
afferma che i pesi non sono coperti dalla MIT del codice e sono forniti per
scopi scientifici. Il [README del suo fork](https://github.com/adefossez/demucs#license)
precisa che la licenza di HTDemucs-6s non e' chiara e che non puo'
concederla. Restano esclusi dal repository e da ogni pacchetto finche'
la titolarita' e i permessi per l'uso concreto non sono documentati.
Il download personale dalla fonte originale non cambia questi termini.

## Fonti primarie per la verifica del build

- [FFmpeg: condizioni e checklist](https://ffmpeg.org/legal.html)
- [Gyan: licenza delle build Windows](https://www.gyan.dev/ffmpeg/builds/)
- [yt-dlp: licenza del sorgente e degli eseguibili](https://github.com/yt-dlp/yt-dlp#licensing)
- [yt-dlp: avvisi inclusi nei binari](https://github.com/yt-dlp/yt-dlp/blob/master/THIRD_PARTY_LICENSES.txt)
- [ONNX Runtime: licenza](https://github.com/microsoft/onnxruntime/blob/main/LICENSE)
- [ONNX Runtime: avvisi per terzi](https://github.com/microsoft/onnxruntime/blob/main/ThirdPartyNotices.txt)
- [Demucs ONNX: sorgente vendorizzato](https://github.com/HRSadeghi/demucs-onnx)
