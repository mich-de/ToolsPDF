# Tools PDF

Di Michele De Angelis. Barra laterale per Windows, portable: un solo `ToolsPDF.exe`, nessuna installazione, solo DLL di sistema.
Si trascinano i file sulle zone della barra.

| Zona | Cosa fa |
|---|---|
| Comprimi | Porta PDF, immagini, Word ed Excel sotto il limite scelto (1, 2, 5 o 10 MB). |
| Dividi | Un PDF per pagina nella cartella `nome_pagine`. |
| Testo | OCR: le scansioni diventano selezionabili e ricercabili (PaddleOCR con la cartella `ocr`, altrimenti OCR di Windows). |
| Word | PDF e scansioni in `.docx`. |
| Strumenti | Ruota, estrai o elimina pagine; numeri di pagina, timbro, firma come immagine, password AES-256; pagine in JPG. |
| Unisci | Vassoio di file da ordinare e unire in un PDF. |

I file si salvano accanto all'originale. Per gli allegati di Outlook e i file nelle cartelle temporanee chiede dove salvare: nulla finisce in una cartella temporanea.

## Scaricare

Ultima versione: [Releases](https://github.com/mich-de/ToolsPDF/releases/latest). Il file `ToolsPDF.exe` da solo basta: usa l'OCR di Windows.
Per il motore OCR nuovo scarica `ToolsPDF-<versione>-portable.zip` (circa 280 MB) e scompattalo in una cartella tua: dentro ci sono `ToolsPDF.exe` e la cartella `ocr`. La barra usa il motore della cartella `ocr` quando la trova accanto a se stessa.

Il motore nuovo legge meglio scansioni storte, foto e moduli, e gestisce anche l'hindi (Impostazioni, "Lingua OCR"). Tutto offline: nessuna immagine o richiesta esce dal PC.

## Aggiornamenti

La barra controlla una volta al giorno se su GitHub c'e' una versione nuova e chiede prima di scaricarla.
Il file viene verificato con l'impronta SHA-256 di `version.txt` e sostituisce l'exe; la nuova versione parte al riavvio della barra.
Nessun documento viene inviato in rete. Per spegnere il controllo: `aggiornamenti=mai` in `ToolsPDF.ini`.

## Compilare

Rust con target `x86_64-pc-windows-gnullvm` e [llvm-mingw](https://github.com/mstorsjo/llvm-mingw) nel `PATH`. Dalla cartella `rust`:

```
cargo test
cargo build --release
```

Struttura del codice e decisioni: [REGISTRO.md](REGISTRO.md).

### Motore OCR (sidecar)

`ToolsPDF.exe` resta leggero: PaddleOCR e PaddlePaddle vivono in `ocr\ocr.exe`, avviato dalla barra solo alla prima richiesta OCR e spento quando la barra si chiude. Protocollo: una riga JSON su stdin, una riga JSON su stdout, nessuna porta e nessun file temporaneo.

```
powershell -ExecutionPolicy Bypass -File rust\ocr\build.ps1
```

Crea il pacchetto in `%LOCALAPPDATA%\ToolsPDF\dist\ocr` (oppure `-Base <cartella>`; serve un Python 3.12 "vero", non quello dello Store). Versioni fissate in `rust/ocr/requirements.txt`. Modelli PP-OCRv5 mobile in `rust/ocr/models` (20 MB): latino e devanagari. Se la cartella `ocr` non c'e' o il motore fallisce, la barra usa l'OCR di Windows.

## Pubblicare una versione

1. Alzare `version` in `rust/Cargo.toml` e fare commit e push.
2. `powershell -ExecutionPolicy Bypass -File rust\ocr\build.ps1` se cambiano motore o modelli.
3. `powershell -File release.ps1 -Notes "cosa cambia"`: test, build, `version.txt` con l'impronta, release `vX.Y.Z` su GitHub. Se la cartella `ocr` e' pronta, allega anche `ToolsPDF-<versione>-portable.zip`.
