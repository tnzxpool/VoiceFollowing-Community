# VoiceFollowing

**1.1.0 RC4 · 1 gennaio 2027** · [Novità della versione](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/tag/v1.1.0-rc4)

[English](README.md) · **Italiano**

Scegli **un solo download**. Ogni pacchetto contiene Studio e LIVE già compilati.

- **[Scarica per Windows x64](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc4/VoiceFollowing-1.1.0-RC4-Windows-x64.zip)** · ZIP · 283 MB
- **[Scarica per Mac · Apple Silicon (M1, M2, …)](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc4/VoiceFollowing-1.1.0-RC4-macOS-Silicon-test1.zip)** · ZIP · Test 1 · 130 MB
- **[Scarica per Mac · Intel](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc4/VoiceFollowing-1.1.0-RC4-macOS-Intel-test1.zip)** · ZIP · Test 1 · 131 MB
- **[Scarica per Ubuntu 24.04 x86_64](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc4/VoiceFollowing-1.1.0-RC4-Linux-amd64.deb)** · DEB · 120 MB

**Windows** · Scegli **Estrai tutto** e indica una cartella nuova in cui puoi scrivere. Fai doppio clic su **VoiceFollowing.exe**. Lascia la cartella **Programma** accanto al file. L’eseguibile è privo di firma digitale e [SmartScreen](https://learn.microsoft.com/it-it/windows/apps/package-and-deploy/smartscreen-reputation) può mostrare un avviso.

**Mac** · Serve macOS 13.4 o successivo. Controlla il processore in **menu Apple → Informazioni su questo Mac**. Estrai lo ZIP e fai doppio clic su **VoiceFollowing.app** nel Finder. Entrambe le versioni di prova hanno firma locale e sono prive di notarizzazione Apple. [Gatekeeper](https://support.apple.com/it-it/102445) può bloccare l’apertura.

**Ubuntu 24.04** · Fai doppio clic sul file **.deb**, scegli **Installa** e apri **VoiceFollowing** dal menu Applicazioni. Se vedi un archivio, usa **Apri con → Centro applicazioni**.

<details>
<summary>Primo avvio, avvisi di sicurezza e archivio portatile Linux</summary>

- Apri solo file di cui conosci la provenienza. Lascia attive le protezioni di sistema. Se il computer segnala malware o un file danneggiato, fermati.
- Su **Windows** serve [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/). Se è già presente, sei a posto.
- Su **Mac** l’app può chiederti di scaricare gli strumenti audio FFmpeg e ffprobe. Si apre nel browser e funziona sul tuo computer.
- **Ubuntu** installa anche FFmpeg se manca. Per riaprire Studio premi di nuovo l’icona. Chiudi la sessione da **File → Esci**. [Guida e sorgente del launcher](https://github.com/tnzxpool/VoiceFollowing-Community/tree/f241e8c86846e42439f59a85aa146aa2135b6906/live-port/linux-deb) · [SHA-256 del DEB](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc4/VoiceFollowing-1.1.0-RC4-Linux-amd64.deb.sha256)
- **Alternativa portatile** · [Archivio Linux x86_64](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc4/VoiceFollowing-1.1.0-RC4-Linux-x86_64.tar.gz). Installa FFmpeg con ffprobe, estrai il TAR.GZ ed esegui `bash VoiceFollowing.command` dalla cartella estratta.

</details>

**Dalla scaletta alle basi per le prove.** Togli lo strumento che vuoi suonare e salva un mix diverso per ogni brano. Sul palco hai davanti testo, accordi, scaletta e mixer. Se canti senza base, VoiceFollowing segue la tua voce e fa scorrere il testo mentre canti.

Di **Nizix · HTNZ Lab**. Gratuito e open source per Windows, macOS e Linux, senza registrazione né limiti di tempo.

**L’interfaccia e la guida rapida sono disponibili in 30 lingue**, contando separatamente il cinese semplificato e quello tradizionale. La funzione **Segui voce** riconosce il canto in italiano e inglese.

[Guida rapida](prototypes/vf-portable/Manuale.html) · [Segnala un problema](https://github.com/tnzxpool/VoiceFollowing-Releases/issues/new) · [Sostieni lo sviluppo](https://htnzlab.it/voicefollowing/contributo)

![VoiceFollowing in LIVE con gli accordi sotto le parole, la scaletta e il mixer a sei canali con il basso disattivato](docs/voicefollowing-live.png)

*Esempio in modalità LIVE con dati di prova. Il basso è a zero per lasciare spazio a chi suona.*

## Cosa cambia nella RC4

- In **Brani**, seleziona lo strumento e confronta le prove nello stesso punto della forma d’onda. L’ascolto del residuo di **Altri** è temporaneo.
- In **Tempo e click**, **A** fa seguire al click il tempo rilevato. **B** prepara la base e le singole tracce a un BPM fisso. Controlla attacchi, parole e accordi prima di suonare.
- La scaletta di **LIVE** è più compatta. Premi un titolo per preparare il brano. Testo e accordi sono su un leggio separato dal mixer.
- I 35 profili specialistici si scaricano su richiesta. L’analisi **Completa** appare solo se è configurato il classificatore locale opzionale. Qualità e isolamento dipendono dalla registrazione.

**Aggiornamento** · Esporta prima la scaletta. Installa il DEB oppure estrai la RC4 in una nuova cartella, importa l’archivio e verifica il mix prima di archiviare la copia precedente. La ricerca automatica dei testi invia i metadati a LRCLIB. Puoi disattivarla in Opzioni testo.

## Come iniziare

[Changelog](CHANGELOG.md)

1. Su Ubuntu installa il DEB. Su Windows e Mac estrai lo ZIP in una nuova cartella. Conserva quella precedente se contiene brani.
2. In **Brani**, importa un file audio e scegli quali tracce preparare. I modelli per l’elaborazione si scaricano con il tuo consenso.
3. Controlla testo, accordi e click. In **Scalette**, metti i brani in ordine e apri **LIVE**.
4. Per cantare senza base, disattiva **Base**, controlla la lingua del canto e premi **Segui voce**. Per interrompere l’ascolto, premi **Pausa**.

I modelli per il riconoscimento vocale sono inclusi. La precisione dello scorrimento dipende dalla voce, dal rumore di fondo e dalla corrispondenza tra le parole cantate e il testo. Prova la scaletta con il tuo microfono e il tuo impianto prima di un concerto.

## Sorgenti e contributi

La cronologia pubblica dei sorgenti parte dalla revisione 7 della RC3. Per compilare il programma leggi [BUILD.md](BUILD.md). I servizi web di HTNZ Lab, i dati degli utenti, i pesi dei modelli e le credenziali non fanno parte del repository.

Per segnalare un problema indica il sistema operativo, la versione dell’app e i passaggi per riprodurlo. Evita di pubblicare progetti musicali, dati personali o registrazioni. Sono benvenute correzioni, traduzioni e prove su hardware reale.

## Licenza e crediti

Il codice originale dell’applicazione è distribuito secondo la [GNU GPL versione 3](LICENSE), con i termini di attribuzione di [NOTICE.txt](NOTICE.txt). Puoi usarlo anche professionalmente. Se distribuisci una versione modificata conserva i crediti, indica le modifiche e fornisci il sorgente corrispondente secondo la licenza. I singoli componenti con licenza propria conservano le loro condizioni.

VoiceFollowing usa Vosk per il riconoscimento vocale e [StemBatch](https://github.com/tnzxpool/StemBatch) e [rust-stem-separator](https://github.com/tnzxpool/rust-stem-separator) per l’elaborazione audio. Ringraziamo gli autori delle librerie, degli strumenti e dei modelli utilizzati. Vedi gli [avvisi di terze parti](THIRD_PARTY_NOTICES.md).
