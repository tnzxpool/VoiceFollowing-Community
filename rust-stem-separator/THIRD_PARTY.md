# Componenti esterni e provenienza

## Motore BS-RoFormer opzionale

`vendor/candle-roformer` deriva da AlexeyShirshov/candle-roformer, commit
`4f1ace6`, licenza MIT. Conserva `LICENSE` e `UPSTREAM.md` con le modifiche
locali. La CLI MP3 usa `rusty_mp3` 0.8.0, licenza Apache-2.0. I loro sorgenti
non sono checkpoint e non concedono diritti sui pesi chitarra, basso o Mega53.
Il repository e il pacchetto sorgente escludono tutti i pesi e l'audio privato.
La verifica degli avvisi completi delle dipendenze della precisa build binaria
resta un gate distinto prima di distribuire l'eseguibile.

Fonti: https://github.com/AlexeyShirshov/candle-roformer ;
https://crates.io/crates/rusty_mp3 . Gli asset numerici Whisper inclusi dal
fork sono attribuiti nel suo `assets/whisper/README.md` (Candle MIT/Apache-2.0,
OpenAI Whisper MIT); non vengono usati dalla feature specialist-bs.

Il codice proprio di questa cartella è MIT (`LICENSE`). Il motore vendorizzato
`vendor/demucs-onnx` proviene da HRSadeghi/demucs-onnx, commit
`757ab9face37c20edd2e08ac82410da82320763b`, ed è MIT con la sua
attribuzione e `LICENSE`. Le dipendenze Cargo effettive sono fissate in
`Cargo.lock`; gli avvisi per una distribuzione binaria vanno ricavati da
quella build.

Il repository sorgente **non include** modello `htdemucs_6s.onnx`, sidecar,
ONNX Runtime, FFmpeg/FFprobe, musica o file dell'utente. Il modello e la sua
provenienza/licenza richiedono una verifica separata. Il codice non avvia
download di musica o modelli. La dipendenza Cargo `ort` può ottenere la
libreria ONNX Runtime durante la compilazione.

Se si distribuiscono binari in futuro, controllare la build precisa di FFmpeg
(LGPL o GPL secondo configurazione), LAME (LGPL) e ONNX Runtime (MIT con avvisi
per terzi) e includere i testi e gli avvisi richiesti. Le licenze del codice
Rust non estendono i loro permessi ai pesi.

La build FFmpeg/FFprobe 9.1 di Gyan usata nei test locali e' una build
statica GPLv3 (la sua configurazione abilita GPL e version3); **non** e' nel
pacchetto sorgente di questa crate. Il distributore classifica le proprie
build come GPLv3. Una futura distribuzione binaria deve identificare la build
effettivamente inclusa e rispettarne i termini, senza etichettare l'intero
pacchetto MIT sulla base della sola licenza del wrapper. `yt-dlp.exe` non e'
una dipendenza di questo separatore locale; nella pipeline VoiceFollowing piu'
ampia l'eseguibile PyInstaller include Python e componenti GPLv3+, quindi
richiede una decisione distinta prima di un pacchetto senza Python.

Fonti primarie:
- https://github.com/HRSadeghi/demucs-onnx
- https://ffmpeg.org/legal.html
- https://ffmpeg.org/ffmpeg-codecs.html#libmp3lame
- https://lame.sourceforge.io/
- https://github.com/microsoft/onnxruntime/blob/main/LICENSE
- https://github.com/microsoft/onnxruntime/blob/main/ThirdPartyNotices.txt
- https://www.gyan.dev/ffmpeg/builds/
- https://github.com/yt-dlp/yt-dlp/blob/master/README.md#licensing

## Stato dei pesi (verifica 2026-12-08)

La pagina Hugging Face `HRSadeghi/demucs-onnx` dichiara `license:mit` nei
metadati, ma la stessa scheda descrive i checkpoint Demucs v3/v4 come
non commerciali (`CC BY-NC 4.0`). Il README GitHub del motore descrive
invece i pesi originali come MIT. In una risposta diretta sul progetto
Demucs, lo sviluppatore Alexandre Defossez precisa che i pesi non sono
coperti dalla MIT e sono forniti solo per scopi scientifici; in un'altra
risposta li descrive come destinati alla ricerca. Queste dichiarazioni sono
incompatibili con la pretesa di riutilizzo commerciale MIT. La sigla
`CC BY-NC 4.0` nella scheda HF non prova da sola che il titolare abbia
concesso proprio quella licenza: non dedurre i diritti sui pesi dalla MIT
del codice o dai soli metadati Hugging Face. Fino a chiarimento del
titolare, non includere i pesi nel repository o nel pacchetto VoiceFollowing
e non considerare un click di download personale come soluzione automatica
alle eventuali restrizioni d'uso.

Fonti: https://huggingface.co/HRSadeghi/demucs-onnx ;
https://github.com/HRSadeghi/demucs-onnx ;
https://github.com/facebookresearch/demucs/issues/327 ;
https://github.com/facebookresearch/demucs/issues/508 ;
https://github.com/facebookresearch/demucs/blob/main/LICENSE .

Il [README del fork mantenuto dall'autore](https://github.com/adefossez/demucs#license)
precisa ulteriormente che HTDemucs-6s fu addestrato su dati interni Meta, che
la licenza dei pesi non e' chiara e che l'autore non puo' concederla. Chiede
esplicitamente di non scrivergli per ulteriori chiarimenti. Non attribuire a
lui il potere di autorizzare il riuso e non presentare una conferma di lettura
o un download personale come concessione commerciale. La procedura pubblica
mostra le fonti e permette solo il download manuale dal pubblicatore, se
l'utente dispone dei diritti per il proprio uso. Auto-download disabilitato.
