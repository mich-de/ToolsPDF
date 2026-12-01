//! Riconoscimento del testo con l'OCR integrato in Windows: nessun file o modello da portarsi dietro.

use std::sync::OnceLock;

use image::RgbImage;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Win32::System::Com::CoIncrementMTAUsage;

use super::text_layer::Word;

pub(super) const MAX_DIMENSION: u32 = 10000;

/// Vero se c'e' un motore OCR utilizzabile: il sidecar PaddleOCR accanto
/// alla barra oppure almeno una lingua con riconoscimento del testo in Windows.
pub fn available() -> bool {
    super::paddle::available() || windows_available()
}

fn windows_available() -> bool {
    in_com_thread(|| OcrEngine::TryCreateFromUserProfileLanguages().is_ok()).unwrap_or(false)
}

/// Nome del motore in uso, mostrato nella pagina Info.
pub fn engine_name() -> &'static str {
    if super::paddle::available() {
        "PaddleOCR"
    } else if windows_available() {
        "OCR di Windows"
    } else {
        "nessun motore disponibile"
    }
}

/// Parole trovate, con coordinate normalizzate da 0 a 1 rispetto all'immagine.
/// Se il sidecar PaddleOCR e' installato lo usa; altrimenti (o se il sidecar
/// fallisce) passa all'OCR di Windows, che resta la rete di sicurezza.
pub fn recognize(image: &RgbImage) -> Result<Vec<Word>, String> {
    if super::paddle::available() {
        let lang = if super::ocr_devanagari() { "devanagari" } else { "latino" };
        match super::paddle::recognize(image, lang) {
            Ok(words) => return Ok(words),
            Err(error) => eprintln!("PaddleOCR non riuscito ({error}): uso l'OCR di Windows"),
        }
    }
    recognize_windows(image)
}

fn recognize_windows(image: &RgbImage) -> Result<Vec<Word>, String> {
    in_com_thread(|| recognize_inner(image)).unwrap_or_else(|| Err("OCR non avviabile".into()))
}

/// L'OCR gira in un thread MTA: il worker resta STA per i dialoghi di salvataggio.
/// L'MTA resta vivo fino all'uscita: la libreria tiene in cache gli oggetti WinRT e, se
/// venisse chiuso, quei riferimenti punterebbero a una DLL gia' scaricata.
fn in_com_thread<T: Send>(action: impl FnOnce() -> T + Send) -> Option<T> {
    static MTA_READY: OnceLock<bool> = OnceLock::new();
    let ready = *MTA_READY.get_or_init(|| unsafe { CoIncrementMTAUsage() }.is_ok());
    if !ready {
        return None;
    }
    std::thread::scope(|scope| scope.spawn(action).join().ok())
}

fn recognize_inner(image: &RgbImage) -> Result<Vec<Word>, String> {
    let (w, h) = image.dimensions();
    if w == 0 || h == 0 {
        return Ok(Vec::new());
    }
    let scaled;
    let image = if w.max(h) > MAX_DIMENSION {
        let (nw, nh) = if h > w {
            (((w as u64 * MAX_DIMENSION as u64 / h as u64) as u32).max(1), MAX_DIMENSION)
        } else {
            (MAX_DIMENSION, ((h as u64 * MAX_DIMENSION as u64 / w as u64) as u32).max(1))
        };
        scaled = image::imageops::resize(image, nw, nh, image::imageops::FilterType::Triangle);
        &scaled
    } else {
        image
    };
    let (width, height) = image.dimensions();
    let describe = |e: windows::core::Error| e.message();

    let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(describe)?;
    let mut bgra = Vec::with_capacity(width as usize * height as usize * 4);
    for pixel in image.pixels() {
        bgra.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
    }
    let buffer = CryptographicBuffer::CreateFromByteArray(&bgra).map_err(describe)?;
    let bitmap = SoftwareBitmap::CreateWithAlpha(BitmapPixelFormat::Bgra8, width as i32, height as i32, BitmapAlphaMode::Premultiplied)
        .map_err(describe)?;
    bitmap.CopyFromBuffer(&buffer).map_err(describe)?;

    let result = engine.RecognizeAsync(&bitmap).map_err(describe)?.join().map_err(describe)?;
    let mut words = Vec::new();
    for line in result.Lines().map_err(describe)? {
        for word in line.Words().map_err(describe)? {
            let text = word.Text().map_err(describe)?.to_string();
            let rect = word.BoundingRect().map_err(describe)?;
            if text.trim().is_empty() || rect.Width <= 0.0 || rect.Height <= 0.0 {
                continue;
            }
            words.push(Word {
                text,
                x: rect.X / width as f32,
                y: rect.Y / height as f32,
                w: rect.Width / width as f32,
                h: rect.Height / height as f32,
            });
        }
    }
    Ok(words)
}
