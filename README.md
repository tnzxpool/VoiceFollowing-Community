# VoiceFollowing

**Canti tu, il testo ti segue.** VoiceFollowing è un programma per preparare una base, mettere in ordine testo e accordi e suonare dal vivo con una scaletta.

Di **Nizix · HTNZ Lab**. Gratuito, senza registrazione e senza limiti di tempo.

[Scarica per Windows, macOS e Linux](https://htnzlab.it/prodotti/voicefollowing/index.html#download) · [Guida](prototypes/vf-portable/Manuale.html) · [Segnala un problema](https://github.com/tnzxpool/VoiceFollowing-Releases/issues/new) · [Sostieni lo sviluppo](https://htnzlab.it/voicefollowing/contributo)

![VoiceFollowing in LIVE con gli accordi sotto le parole, la scaletta e il mixer a sei canali con il basso disattivato](docs/voicefollowing-live.png)

*Esempio in modalità LIVE con dati di prova. Il basso è a zero per lasciare spazio a chi suona.*

## Come iniziare

1. Estrai il pacchetto in una nuova cartella. Conserva quella precedente se contiene brani.
2. In **Brani** importa un file audio e scegli quali tracce preparare. I modelli per l’elaborazione si scaricano con il tuo consenso.
3. Controlla testo, accordi e click. In **Scalette** metti i brani in ordine e apri **LIVE**.
4. Per cantare senza base, disattiva **Base**, controlla la lingua e premi **Segui voce**. Il microfono segue il testo in italiano e inglese. Pausa interrompe l’ascolto.

I modelli del microfono sono inclusi. Il riconoscimento del canto dipende dalla voce, dal rumore e dalla corrispondenza tra le parole cantate e il testo. Prova la scaletta con il tuo impianto prima di un concerto.

## Sorgenti e contributi

Questa è la prima pubblicazione dei sorgenti dell’applicazione a partire dalla revisione 7 della RC3. La cronologia pubblica comincia qui. Per compilare il programma leggi [BUILD.md](BUILD.md). I servizi web di HTNZ Lab, i dati degli utenti, i modelli e le credenziali non fanno parte dei sorgenti dell’applicazione.

Per segnalare un problema indica il sistema operativo, la versione e le azioni per riprodurlo. Evita di pubblicare progetti musicali, dati personali o registrazioni. Sono benvenute correzioni, traduzioni e prove su hardware reale.

## Licenza

Il codice originale dell’applicazione è distribuito secondo la [GNU GPL versione 3](LICENSE), con i termini di attribuzione di [NOTICE.txt](NOTICE.txt). Puoi usarlo anche professionalmente. Se distribuisci una versione modificata conserva i crediti, indica le modifiche e fornisci il sorgente corrispondente secondo la licenza. I singoli componenti con licenza propria conservano le loro condizioni.

Il riconoscimento vocale utilizza Vosk. Il lavoro audio include [StemBatch](https://github.com/tnzxpool/StemBatch) e [rust-stem-separator](https://github.com/tnzxpool/rust-stem-separator). Ringraziamo gli autori delle librerie, degli strumenti e dei modelli utilizzati. Vedi [avvisi di terze parti](THIRD_PARTY_NOTICES.md).

---

VoiceFollowing is a free desktop application for preparing backing tracks, editing lyrics and chords, and performing with a live mixer. No registration is required. [Build instructions](BUILD.md) · [License](LICENSE) · [Attribution and component terms](NOTICE.txt).
