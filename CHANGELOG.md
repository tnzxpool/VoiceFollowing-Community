# Changelog

## 1.1.0 RC4 · 1 gennaio 2027

- Brani ed editor con selezione evidenziata, forme d’onda per strumento, prove e ascolto del residuo senza modificare il mix.
- Scalette e LIVE con titoli selezionabili e leggio separato. Comandi per testo e accordi raggruppati.
- A segue il tempo rilevato. B prepara una base a tempo fisso e conserva la corrispondenza tra tracce e parole.
- Quattro profili aggiuntivi per fisarmonica, armonica, organo e sintetizzatore. Classificatore automatico opzionale. Verifica delle configurazioni di basso, archi, batteria e cori corretta.
- L’avviso al primo utilizzo mostra il download. I modelli opzionali distinguono errori di rete, verifica dei file e installazione. Le nuove voci senza traduzione usano l’inglese.
- Esporta la scaletta prima di aggiornare. I pacchetti Mac restano versioni di prova con firma locale e senza notarizzazione Apple.

## RC3 r9 · Windows x64, Linux x86_64 e prove macOS Intel e Silicon

- Brani propone prima YouTube e accetta più righe. L'importazione locale resta disponibile.
- La ricerca automatica su LRCLIB è attiva inizialmente. Invia metadati del brano a LRCLIB e si può disattivare nelle opzioni del testo. La ricerca gestisce meglio virgolette, anni e titoli estesi.
- «Sincronizza voce e accordi» usa il canto della registrazione e dispone gli accordi sul testo. Il modello vocale locale richiede un download facoltativo. Controlla parole e accordi prima del live, soprattutto dopo introduzioni lunghe.
- Click con controllo del tempo dimezzato e raddoppio salvato per brano. LIVE lascia più spazio alla scaletta.

**Aggiornamento** — Esporta l’archivio dalla vecchia copia, estrai il nuovo pacchetto in una cartella separata e importa l’archivio. Conserva l’originale fino alla verifica. Su Windows apri VoiceFollowing.exe con WebView2 installato. Su Ubuntu 24.04 installa FFmpeg con ffprobe e avvia VoiceFollowing.command dalla cartella estratta.

**Avviso Mac** — La r8 manca dell’icona .app e può fallire al primo download degli strumenti. Scegli r9 test 2 per il tuo processore. Estrai con Utility Compressione e apri VoiceFollowing.app dal Finder su macOS 13.4 o successivo. La firma è locale, senza notarizzazione Apple. Gatekeeper può bloccare l’avvio. Mantieni attive le protezioni. Restano da verificare su Mac reali il primo avvio dopo il download, il microfono e il LIVE.

**English** — Multiline imports, automatic LRCLIB metadata lookup (opt out in lyrics settings), vocal alignment with inline chords, per-song double time and a larger LIVE setlist. Export your archive first and keep the previous copy. Mac r8 has a launcher issue. The new Mac packages are test builds, locally signed without Apple notarization. Open VoiceFollowing.app from Finder. Gatekeeper may block first launch. Keep system protections enabled.

[Source and build files](https://github.com/tnzxpool/VoiceFollowing-Community/tree/v1.1.0-rc3-r9) · [Native checks](https://github.com/tnzxpool/VoiceFollowing-Community/actions/runs/51631791361)

## 2026-12-24 · RC3 r9 test 1 / RC3 r8

**Mac Intel e Apple Silicon · RC3 r8** — Estrai tutto lo ZIP con Utility Compressione in una cartella scrivibile. Questa revisione non contiene una `.app`. Fai doppio clic su **VoiceFollowing.command** e lascia aperto il Terminale mentre usi Studio nel browser. Non devi digitare comandi. Se mancano FFmpeg o FFprobe, il primo avvio può interrompersi prima dello scaricamento.

**Prova r9 test 1 · macOS 13.4 o successivo** — [Apple Silicon](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc3-r9-test1/VoiceFollowing-1.1.0-RC3-macOS-Silicon-r9-test1.zip) · [Intel](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc3-r9-test1/VoiceFollowing-1.1.0-RC3-macOS-Intel-r9-test1.zip). Scegli il processore indicato in “Informazioni su questo Mac” e avvia VoiceFollowing.app dal Finder. [Istruzioni e limiti della prova](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/tag/v1.1.0-rc3-r9-test1).

**Sicurezza** — I pacchetti Mac hanno firma locale e sono privi di notarizzazione Apple. Gatekeeper può bloccarli. Se macOS segnala danni o malware, fermati e lascia attive le protezioni.

Su Intel e Apple Silicon la r9 di prova corregge la lettura del nome del processore durante il primo download degli strumenti audio. I due ZIP r8 contengono lo stesso script. Gli archivi già pubblicati sono invariati.

---

**Intel and Apple Silicon Macs · RC3 r8** — Extract the entire ZIP with Archive Utility into a writable folder. There is no `.app` in r8. Double-click **VoiceFollowing.command** and keep Terminal open while using Studio in your browser. No typing is required. If FFmpeg or FFprobe is missing, the launcher may stop before downloading the tools.

**r9 test 1 · macOS 13.4 or later** — [Apple Silicon](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc3-r9-test1/VoiceFollowing-1.1.0-RC3-macOS-Silicon-r9-test1.zip) · [Intel](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc3-r9-test1/VoiceFollowing-1.1.0-RC3-macOS-Intel-r9-test1.zip). Check About This Mac to choose the right build and open VoiceFollowing.app from Finder. [Test instructions and limitations](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/tag/v1.1.0-rc3-r9-test1).

**Security** — Mac packages are locally signed and have not been notarized by Apple. Gatekeeper may block them. If macOS reports damage or malware, stop and leave security protections enabled.

Both Mac test builds fix processor variable parsing during the initial audio tools download. Both r8 archives contain the same launcher script. The published r8 packages are unchanged.
