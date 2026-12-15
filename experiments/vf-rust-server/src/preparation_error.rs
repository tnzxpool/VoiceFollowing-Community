use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

// A decoder can print many progress lines. Never send paths, URLs or raw stderr to the player.
pub fn describe(path: &Path, code: i32, youtube: bool) -> String {
    let mut bytes = Vec::new();
    if let Ok(mut file) = File::open(path) {
        let start = file.metadata().map(|m| m.len().saturating_sub(32768)).unwrap_or(0);
        if file.seek(SeekFrom::Start(start)).is_ok() {
            let _ = file.take(32768).read_to_end(&mut bytes);
        }
    }
    let tail = String::from_utf8_lossy(&bytes);
    let hint = classify(&tail, code, youtube);
    if hint.is_empty() {
        format!("Il motore si è fermato senza specificare la causa (codice {code}). Riprova con un MP3 locale. Se ricapita, comunica il codice all’assistenza.")
    } else {
        hint.to_owned()
    }
}

fn classify(tail: &str, code: i32, youtube: bool) -> &'static str {
    let lower = tail.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(*w));
    if code == 0 {
        return "Il motore non ha consegnato le tracce alla libreria. Controlla lo spazio libero e riprova.";
    }
    if code as u32 == 0xc000001d || has(&["illegal instruction", "unsupported cpu"]) {
        return "Il processore non supporta questo motore. Scegli un altro modello.";
    }
    if has(&["no space left", "disk full", "disco insufficiente", "spazio insufficiente", "os error 112)"]) {
        return "Spazio insufficiente sul disco. Libera spazio e riprova.";
    }
    if has(&["out of memory", "cannot allocate memory", "bad_alloc", "memory allocation of", "ram insufficiente", "memoria insufficiente", "memoria disponibile insufficiente", "per proteggere la memoria", "os error 1455)"]) {
        return "Memoria insufficiente. Chiudi altre applicazioni o scegli un modello più leggero.";
    }
    if has(&["permission denied", "access is denied", "accesso negato", "os error 5)"]) {
        return "Accesso negato. Verifica i permessi del file e della cartella del progetto.";
    }
    if has(&["hash mismatch", "checksum mismatch", "digest mismatch"]) {
        return "La verifica del file scaricato è fallita. Controlla il download in Modelli.";
    }
    if has(&["connection refused", "connection reset", "failed to lookup address", "network is unreachable"]) {
        return "Connessione interrotta. Controlla la rete e riprova.";
    }
    if has(&["invalid data found when processing input", "unsupported codec", "invalid audio"]) {
        return "Audio danneggiato o formato non supportato. Prova una copia MP3.";
    }
    if has(&["percorso temporaneo youtube"]) {
        return "Impossibile creare i file temporanei. Estrai VoiceFollowing in una cartella breve e scrivibile.";
    }
    if has(&["il componente youtube non ha potuto scaricare", "youtube non offre un formato", "il componente youtube non ha prodotto audio"]) {
        return "Download YouTube non riuscito. Scegli un’altra versione o importa un file audio locale. La separazione non è iniziata.";
    }
    if tail.contains("checkpoint SCNet") {
        "Il modello SCNet non è riconosciuto. Controlla Gestisci modelli."
    } else if tail.contains("non contiene una traccia audio") {
        "Il file non contiene una traccia audio."
    } else if tail.contains("limite di 10 minuti") {
        "La traccia audio supera il limite di 10 minuti per SCNet."
    } else if tail.contains("decodificare la prima traccia audio") || tail.contains("leggere il contenitore") {
        "Il contenitore o la traccia audio non sono leggibili."
    } else if tail.contains("originale è cambiato") {
        "Il file originale è cambiato mentre il lavoro era in corso."
    } else if youtube && tail.contains(vf_core::youtube_public::YOUTUBE_BOT_CHECK) {
        "YouTube ha richiesto una verifica anti-bot. Riprova più tardi oppure importa un file audio."
    } else if youtube && tail.contains(vf_core::youtube_public::YOUTUBE_SIGN_IN) {
        "YouTube richiede l’accesso per questo video. Puoi importare un file audio locale."
    } else if youtube &&
        (tail.contains("Tempo di attesa del flusso") || tail.contains("solo una parte del file audio") ||
         tail.contains("Audio incompleto")) {
        "Il trasferimento dell’audio YouTube si è interrotto. Riprova il brano."
    } else if youtube &&
        (tail.contains("flusso audio diretto") || tail.contains("flusso pubblico") ||
         tail.contains("non consente questa acquisizione") || tail.contains("pagina YouTube non è disponibile") ||
         tail.contains("dati pubblici del video")) {
        "L’audio di questa versione non è disponibile da YouTube. Scegli un’altra versione o importa l’MP3."
    } else if has(&["timed out", "timeout"]) {
        "Tempo di attesa esaurito. Riprova o importa un file locale."
    } else {
        ""
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diagnostic_does_not_echo_input() {
        assert!(classify("Il componente YouTube non ha potuto scaricare l’audio della versione scelta.", 1, true).contains("Download YouTube"));
        assert!(classify("Memoria disponibile insufficiente: 241 MiB liberi", 1, false).contains("Memoria"));
        assert_eq!(classify("PROGRAM secret", 1, false), "");
        assert!(classify("CUDA out of memory", 1, false).contains("Memoria"));
        assert!(classify("No space left on device", 1, false).contains("Spazio"));
        assert!(classify("", -1073741795, false).contains("processore"));
        assert!(classify("connection reset", 1, true).contains("rete"));
        assert!(classify("non contiene una traccia audio", 1, false).contains("audio"));
    }
}
