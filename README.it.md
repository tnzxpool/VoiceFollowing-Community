# VoiceFollowing

**1.1.0 RC4 · 1 gennaio 2027** · [Scarica](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/tag/v1.1.0-rc4)

[English](README.md) · **Italiano**

**Dalla scaletta alle basi per le prove.** Togli lo strumento che vuoi suonare e salva un mix diverso per ogni brano. Sul palco hai davanti testo, accordi, scaletta e mixer. Se canti senza base, VoiceFollowing segue la tua voce e fa scorrere il testo mentre canti.

Di **Nizix · HTNZ Lab**. Gratuito e open source per Windows, macOS e Linux, senza registrazione né limiti di tempo.

**L’interfaccia e la guida rapida sono disponibili in 30 lingue**, contando separatamente il cinese semplificato e quello tradizionale. La funzione **Segui voce** riconosce il canto in italiano e inglese.

[Scarica VoiceFollowing](https://htnzlab.it/prodotti/voicefollowing/index.html#download) · [Guida rapida](prototypes/vf-portable/Manuale.html) · [Segnala un problema](https://github.com/tnzxpool/VoiceFollowing-Releases/issues/new) · [Sostieni lo sviluppo](https://htnzlab.it/voicefollowing/contributo)

![VoiceFollowing in LIVE con gli accordi sotto le parole, la scaletta e il mixer a sei canali con il basso disattivato](docs/voicefollowing-live.png)

*Esempio in modalità LIVE con dati di prova. Il basso è a zero per lasciare spazio a chi suona.*

## Cosa cambia nella RC4

- In **Brani**, seleziona lo strumento e confronta le prove nello stesso punto della forma d’onda. L’ascolto del residuo di **Altri** è temporaneo.
- In **Tempo e click**, **A** fa seguire al click il tempo rilevato. **B** prepara la base e le singole tracce a un BPM fisso. Controlla attacchi, parole e accordi prima di suonare.
- La scaletta di **LIVE** è più compatta. Premi un titolo per preparare il brano. Testo e accordi sono su un leggio separato dal mixer.
- I 35 profili specialistici si scaricano su richiesta. L’analisi **Completa** appare solo se è configurato il classificatore locale opzionale. Qualità e isolamento dipendono dalla registrazione.

**Aggiornamento** · Esporta prima la scaletta. Estrai la RC4 in una nuova cartella, importa l’archivio e verifica il mix prima di archiviare la copia precedente. La ricerca automatica dei testi invia i metadati a LRCLIB. Puoi disattivarla in Opzioni testo.

## Come iniziare

**Prova RC4 test 1 · macOS 13.4 o successivo** — [Apple Silicon](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc4/VoiceFollowing-1.1.0-RC4-macOS-Silicon-test1.zip) · [Intel](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc4/VoiceFollowing-1.1.0-RC4-macOS-Intel-test1.zip). Scegli il processore indicato in “Informazioni su questo Mac” e avvia VoiceFollowing.app dal Finder. [Istruzioni e limiti della prova](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/tag/v1.1.0-rc4).

**Sicurezza** — I pacchetti Mac hanno firma locale e sono privi di notarizzazione Apple. Gatekeeper può bloccarli. Se macOS segnala danni o malware, fermati e lascia attive le protezioni.

[Changelog](CHANGELOG.md)

1. Estrai il pacchetto in una nuova cartella. Conserva quella precedente se contiene brani.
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
