//! Motore OCR PaddleOCR in un processo Python separato (sidecar).
//!
//! ToolsPDF.exe resta un solo file leggero: PaddlePaddle e PaddleOCR pesano
//! centinaia di MB e non si possono incorporare. Il sidecar vive in
//! `ocr\ocr.exe` accanto alla barra (PyInstaller, modelli in `ocr\models`) e
//! viene avviato solo alla prima richiesta OCR.
//!
//! Protocollo: una riga JSON per richiesta, una riga JSON per risposta su
//! stdin/stdout. Niente rete, niente file temporanei, niente porte TCP.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Mutex, OnceLock};

use base64::Engine;
use image::RgbImage;
use serde_json::{json, Value};

use super::text_layer::Word;

/// Lato massimo inviato a Paddle: il rilevatore riduce comunque a 1600 px,
/// quindi mandare di piu' allunga solo il trasferimento.
pub const MAX_SIDE: u32 = 1600;

struct Client {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

/// Percorso del sidecar: `ocr\ocr.exe` accanto all'eseguibile, oppure la
/// variabile TOOLSPDF_OCR_EXE (serve ai test e alle prove in sviluppo).
pub fn exe_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("TOOLSPDF_OCR_EXE") {
        let path = PathBuf::from(path);
        return path.is_file().then_some(path);
    }
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let path = dir.join("ocr").join("ocr.exe");
    path.is_file().then_some(path)
}

/// Vero se il sidecar e' installato accanto alla barra.
pub fn available() -> bool {
    exe_path().is_some()
}

static CLIENT: OnceLock<Mutex<Option<Client>>> = OnceLock::new();

fn client() -> &'static Mutex<Option<Client>> {
    CLIENT.get_or_init(|| Mutex::new(None))
}

fn connect(path: &PathBuf) -> Result<Client, String> {
    let mut command = Command::new(path);
    command
        // Senza questa variabile Paddle, all'avvio, prova a contattare
        // HuggingFace/ModelScope per sapere se i modelli esistono: offline
        // si fermerebbe con "No available model hosting platforms detected".
        .env("PADDLE_PDX_DISABLE_MODEL_SOURCE_CHECK", "True")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().map_err(|e| format!("avvio del motore OCR non riuscito: {e}"))?;
    let input = child.stdin.take().ok_or("motore OCR senza stdin")?;
    let output = BufReader::new(child.stdout.take().ok_or("motore OCR senza stdout")?);
    Ok(Client { child, input, output })
}

impl Client {
    fn call(&mut self, request: &Value) -> Result<Value, String> {
        let mut line = serde_json::to_string(request).map_err(|e| e.to_string())?;
        line.push('\n');
        self.input.write_all(line.as_bytes()).map_err(|e| format!("motore OCR non raggiungibile: {e}"))?;
        self.input.flush().map_err(|e| format!("motore OCR non raggiungibile: {e}"))?;
        let mut answer = String::new();
        let read = self.output.read_line(&mut answer).map_err(|e| format!("risposta OCR non leggibile: {e}"))?;
        if read == 0 {
            return Err("il motore OCR si e' chiuso".into());
        }
        serde_json::from_str(&answer).map_err(|e| format!("risposta OCR non valida: {e}"))
    }
}

/// Riconosce il testo dell'immagine con la lingua scelta ("latino" o
/// "devanagari"). Il primo errore chiude il processo: una chiamata persa
/// (crash, memoria finita) non deve rompere le successive.
pub fn recognize(image: &RgbImage, lang: &str) -> Result<Vec<Word>, String> {
    let path = exe_path().ok_or("motore OCR non installato")?;
    let request = json!({ "image": encode(image), "lang": lang });

    let mut guard = client().lock().map_err(|_| "motore OCR bloccato".to_string())?;
    let mut last = String::new();
    for _ in 0..2 {
        if guard.is_none() {
            *guard = Some(connect(&path)?);
        }
        let client = guard.as_mut().expect("client appena creato");
        match client.call(&request) {
            Ok(answer) => return parse_answer(&answer),
            Err(error) => {
                last = error;
                // Processo morto o protocollo rotto: si riparte da zero.
                if let Some(mut old) = guard.take() {
                    let _ = old.child.kill();
                    let _ = old.child.wait();
                }
            }
        }
    }
    Err(last)
}

/// Risposta JSON -> parole per lo strato di testo.
fn parse_answer(answer: &Value) -> Result<Vec<Word>, String> {
    if !answer.get("success").and_then(Value::as_bool).unwrap_or(false) {
        return Err(answer
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("errore OCR sconosciuto")
            .to_string());
    }
    let words = answer.get("words").and_then(Value::as_array).ok_or("risposta OCR senza parole")?;
    let mut out = Vec::with_capacity(words.len());
    for word in words {
        let text = word.get("text").and_then(Value::as_str).unwrap_or("").trim();
        if text.is_empty() {
            continue;
        }
        let number = |name: &str| word.get(name).and_then(Value::as_f64).unwrap_or(0.0) as f32;
        out.push(Word {
            text: text.to_string(),
            x: number("x").clamp(0.0, 1.0),
            y: number("y").clamp(0.0, 1.0),
            w: number("w").clamp(0.0, 1.0),
            h: number("h").clamp(0.0, 1.0),
        });
    }
    Ok(out)
}

/// PNG in base64; l'immagine viene prima ridotta al lato massimo del modello.
fn encode(image: &RgbImage) -> String {
    let (w, h) = image.dimensions();
    let scaled;
    let image = if w.max(h) > MAX_SIDE {
        let (nw, nh) = if h > w {
            (((w as u64 * MAX_SIDE as u64 / h as u64) as u32).max(1), MAX_SIDE)
        } else {
            (MAX_SIDE, ((h as u64 * MAX_SIDE as u64 / w as u64) as u32).max(1))
        };
        scaled = image::imageops::resize(image, nw, nh, image::imageops::FilterType::Triangle);
        &scaled
    } else {
        image
    };
    let mut png = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).expect("PNG in memoria");
    base64::engine::general_purpose::STANDARD.encode(png)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answer_with_words_becomes_normalized_text() {
        let answer = json!({
            "success": true,
            "text": "Nome: Sanyukta",
            "words": [
                {"text": "Nome:", "x": 0.1, "y": 0.2, "w": 0.05, "h": 0.02},
                {"text": "Sanyukta", "x": 0.16, "y": 0.2, "w": 0.09, "h": 0.02},
                {"text": " ", "x": 0.0, "y": 0.0, "w": 0.0, "h": 0.0}
            ]
        });
        let words = parse_answer(&answer).unwrap();
        assert_eq!(words.len(), 2);
        assert_eq!(words[1].text, "Sanyukta");
        assert!((words[1].x - 0.16).abs() < 1e-6);
    }

    #[test]
    fn failed_answer_keeps_the_engine_message() {
        let answer = json!({"success": false, "error": "immagine non valida"});
        match parse_answer(&answer) {
            Err(error) => assert_eq!(error, "immagine non valida"),
            Ok(_) => panic!("una risposta con errore non deve produrre parole"),
        }
    }

    #[test]
    fn coordinates_outside_the_page_are_clamped() {
        let answer = json!({
            "success": true,
            "words": [{"text": "x", "x": -1.0, "y": 2.0, "w": 3.0, "h": -4.0}]
        });
        let word = &parse_answer(&answer).unwrap()[0];
        assert_eq!((word.x, word.y, word.w, word.h), (0.0, 1.0, 1.0, 0.0));
    }

    /// Prova vera contro il sidecar: si attiva solo a mano, perche' richiede
    /// ocr.exe e un'immagine con del testo stampato.
    ///
    ///     $env:TOOLSPDF_OCR_EXE = "dist\ocr\ocr.exe"
    ///     $env:TOOLSPDF_OCR_IMAGE = "pagina.png"
    ///     cargo test sidecar -- --ignored --nocapture
    #[test]
    #[ignore = "serve ocr.exe e un'immagine: vedi il commento sopra"]
    fn sidecar_reads_a_real_image() {
        let image_path = std::env::var("TOOLSPDF_OCR_IMAGE").expect("TOOLSPDF_OCR_IMAGE non impostata");
        let image = image::open(&image_path).expect("immagine non leggibile").to_rgb8();
        let words = recognize(&image, "latino").expect("il sidecar deve rispondere");
        let text: String = words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
        println!("parole {}: {text}", words.len());
        assert!(words.len() > 3, "poche parole lette: {text}");
        assert!(words.iter().all(|w| (0.0..=1.0).contains(&w.x) && (0.0..=1.0).contains(&w.y)));
    }
}
