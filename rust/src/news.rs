//! Novita' di ogni versione: compaiono una volta, al primo avvio dopo l'aggiornamento.
//! Il testo sta qui, dentro l'exe: niente rete.

/// Versione e novita', la piu' recente per prima.
const NEWS: &[(&str, &str)] = &[(
    "2.0.0",
    "• OCR nuovo: il testo delle scansioni ora lo legge PaddleOCR, nello stesso programma ma in un motore separato nella cartella ocr accanto alla barra. Riconosce meglio le scansioni storte, le foto e i moduli; resta tutto offline.\n\
     • Hindi e devanagari: in Impostazioni c'è \"Lingua OCR\". Scegli Devanagari per i documenti in hindi, marathi e simili; Latino (predefinito) per italiano, inglese e le altre lingue occidentali.\n\
     • Se la cartella ocr non c'è, Tools PDF usa l'OCR di Windows come prima: nessun documento resta senza testo.\n\
     • Le scritte lette restano selezionabili e copiabili; il riquadro di ogni parola segue il testo trovato, anche sulle pagine ruotate.\n",
), (
    "1.5.1",
    "• Comprimi, Dividi e Unisci: se il testo non si riesce a riconoscere, il documento si comprime lo stesso e il riepilogo lo segnala.\n\
     • Scansioni molto grandi: l'OCR non si ferma più sulle pagine oltre 10 000 pixel; la pagina viene rimpicciolita e il testo resta selezionabile.\n",
), (
    "1.5.0",
    "• Scanner: la pagina acquisita si vede in grande accanto ai comandi, prima di inviarla a Testo (OCR) o Comprimi.\n",
), (
    "1.4.0",
    "• Spazio sullo schermo: ora la barra si apre \"Sopra le finestre\" senza spostare le icone del desktop (modificabile in Impostazioni).\n\
     • Scanner di sistema: se sul PC è collegato uno scanner WIA, compare l'icona in alto per scansionare (vetro o alimentatore ADF multipagina) direttamente in Testo (OCR) o Comprimi.\n\
     • Aggiornamenti: banner nella barra quando è disponibile una nuova versione e tasto \"Cerca aggiornamenti\" in Info.\n\
     • Firme: cattura una firma dallo schermo o da una foto; diventa nera su sfondo trasparente. Clic per copiarla, trascinala in Word o Outlook, usala in Strumenti. Gomma e gomma magica, di misura a scelta, per togliere le scritte del modulo.\n\
     • Foto tessera: nuova zona. Trascina una foto: lo sfondo si stacca da solo (bianco o trasparente), formati 35x45, 2x2\" USA e altri con le guide per il volto, messa a fuoco, salvata a 600 DPI. Gli oggetti dietro la persona spariscono da soli; per il resto ci sono gomma e gomma magica.\n\
     • Cartella per zona: in Impostazioni ogni zona può salvare in una cartella sua.",
)];

/// Novita' della versione indicata, se ce ne sono.
pub fn of(version: &str) -> Option<&'static str> {
    NEWS.iter().find(|(v, _)| *v == version).map(|(_, text)| *text)
}

/// Le novita' si mostrano dopo un aggiornamento automatico, oppure se c'era gia' un file di
/// impostazioni e l'ultima versione vista e' diversa (exe sostituito a mano). Mai al primo uso.
pub fn should_show(updated: bool, had_file: bool, seen: Option<&str>, current: &str) -> bool {
    if seen == Some(current) || of(current).is_none() {
        return false;
    }
    updated || had_file
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn news_appear_once_after_an_update_but_not_on_first_use() {
        assert!(should_show(true, false, None, "1.4.0"));
        assert!(should_show(false, true, Some("1.1.1"), "1.4.0"));
        assert!(should_show(false, true, None, "1.4.0"));
        assert!(!should_show(false, false, None, "1.4.0"), "primo uso");
        assert!(!should_show(true, true, Some("1.4.0"), "1.4.0"), "gia' viste");
        assert!(!should_show(true, true, None, "9.9.9"), "versione senza novita'");
        assert!(of(env!("CARGO_PKG_VERSION")).is_some(), "manca il testo delle novita' di questa versione");
    }
}
