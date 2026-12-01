"""Motore OCR di Tools PDF (PaddleOCR, solo CPU, completamente offline).

Il programma Rust avvia questo eseguibile una volta sola e gli parla con una
riga JSON per richiesta e una riga JSON per risposta, su stdin/stdout:

    richiesta: {"image": "<PNG in base64>", "lang": "latino"}
    risposta:  {"success": true, "text": "...", "words": [...], "emails": [...]}

Ogni parola contiene coordinate normalizzate 0..1 rispetto all'immagine
inviata, cosi' Rust le riporta sulla pagina senza sapere a che risoluzione
e' stata letta.

Perche' un processo separato: PaddlePaddle e' pesante (centinaia di MB) e
non si puo' caricare dentro ToolsPDF.exe senza rompere il requisito "un solo
file portable, solo DLL di sistema". Il sidecar si avvia solo quando serve
l'OCR, resta in memoria tra un documento e l'altro e muore con la barra.

Nessuna rete: i modelli sono nella cartella "models" accanto a questo file
(o accanto a ocr.exe quando e' impacchettato con PyInstaller) e la verifica
dei repository online di Paddle e' disattivata prima di importare paddle.
"""

from __future__ import annotations

import base64
import json
import os
import re
import sys
import traceback

# Deve stare prima di "import paddleocr": senza questo Paddle cerca in rete
# se i modelli esistono su HuggingFace/ModelScope e, offline, si ferma.
os.environ.setdefault("PADDLE_PDX_DISABLE_MODEL_SOURCE_CHECK", "True")
# Log di Paddle solo su stderr e solo per errori: stdout e' il canale JSON.
os.environ.setdefault("GLOG_minloglevel", "3")
os.environ.setdefault("FLAGS_logtostderr", "0")

import cv2  # noqa: E402  (OpenCV arriva con PaddleOCR: serve a decodificare il PNG)
import numpy as np  # noqa: E402

# Una lingua = un modello di riconoscimento. Il rilevatore delle righe e' lo
# stesso per tutti (PP-OCRv5 mobile: veloce e sufficiente sui documenti).
LANGS = {
    "latino": ("PP-OCRv5_mobile_det", "latin_PP-OCRv5_mobile_rec"),
    "devanagari": ("PP-OCRv5_mobile_det", "devanagari_PP-OCRv5_mobile_rec"),
}
DEFAULT_LANG = "latino"
# Sotto questa confidenza la riga si scarta: sui documenti rumore e pieghe
# producono righe fantasma che sporcherebbero lo strato di testo.
MIN_SCORE = 0.45
# Lato massimo per il rilevamento: oltre non si guadagna accuratezza e il
# tempo cresce in modo non lineare. Rust manda gia' immagini entro ~2200 px.
DET_LIMIT = 1600

# Risposte su un canale dedicato: Paddle scrive messaggi propri su stdout e
# romperebbe il protocollo. Si duplica il file descriptor 1 e lo si devia
# su NUL: da qui in poi stdout "vero" e' solo la pipe verso Rust.
_protocol_out = os.fdopen(os.dup(1), "w", encoding="utf-8", newline="\n")
_devnull = os.open(os.devnull, os.O_WRONLY)
os.dup2(_devnull, 1)
sys.stdout = open(os.devnull, "w", encoding="utf-8")


def _base_dir() -> str:
    """Cartella dei modelli: accanto a ocr.exe (PyInstaller) o a ocr.py."""
    if getattr(sys, "frozen", False):
        return os.path.dirname(sys.executable)
    return os.path.dirname(os.path.abspath(__file__))


def _model_dir(name: str) -> str:
    return os.path.join(_base_dir(), "models", name)


_engines: dict[str, object] = {}


def _engine(lang: str):
    """Crea (una volta) il motore PaddleOCR per la lingua richiesta."""
    from paddleocr import PaddleOCR

    key = lang if lang in LANGS else DEFAULT_LANG
    if key not in _engines:
        det, rec = LANGS[key]
        _engines[key] = PaddleOCR(
            # Niente classificazione orientamento, raddrizzamento o direzione
            # delle righe: aggiungono secondi e non servono sui PDF dritti.
            use_doc_orientation_classify=False,
            use_doc_unwarping=False,
            use_textline_orientation=False,
            text_detection_model_name=det,
            text_detection_model_dir=_model_dir(det),
            text_recognition_model_name=rec,
            text_recognition_model_dir=_model_dir(rec),
            text_det_limit_side_len=DET_LIMIT,
            text_det_limit_type="max",
        )
    return _engines[key]


def _decode(image_b64: str) -> np.ndarray | None:
    try:
        raw = base64.b64decode(image_b64, validate=True)
    except Exception:
        return None
    if not raw:
        return None
    # cv2.imdecode restituisce BGR, il formato che PaddleOCR si aspetta.
    return cv2.imdecode(np.frombuffer(raw, dtype=np.uint8), cv2.IMREAD_COLOR)


def _page_json(result) -> dict:
    """Estrae righe, parole e riquadri dal risultato di PaddleOCR 3.x.

    PaddleOCR 3 restituisce oggetti con un metodo/proprieta' "json"; il
    contenuto utile sta sotto "res": rec_texts, rec_scores, rec_polys.
    """
    data = result.json if hasattr(result, "json") else result
    if callable(data):
        data = data()
    body = data.get("res", data) if isinstance(data, dict) else {}
    return {
        "texts": body.get("rec_texts") or [],
        "scores": body.get("rec_scores") or [],
        "polys": body.get("rec_polys") or [],
    }


def _normalized_boxes(polys, width: int, height: int):
    """Riquadro (x, y, w, h) normalizzato dal quadrilatero della riga."""
    for poly in polys:
        points = np.asarray(poly, dtype=float).reshape(-1, 2)
        if points.size == 0:
            yield None
            continue
        x0, y0 = points.min(axis=0)
        x1, y1 = points.max(axis=0)
        yield (
            max(0.0, min(1.0, x0 / width)),
            max(0.0, min(1.0, y0 / height)),
            max(0.0, min(1.0, (x1 - x0) / width)),
            max(0.0, min(1.0, (y1 - y0) / height)),
        )


def _split_line(text: str, box) -> list[dict]:
    """Divide una riga nelle parole, spartendo il riquadro per lunghezza.

    Windows OCR restituisce parole singole e lo strato di testo le usa per
    la selezione. PaddleOCR restituisce righe intere: qui si ricava una
    larghezza proporzionale a ogni parola, cosi' la selezione resta buona.
    """
    if box is None:
        return []
    x, y, w, h = box
    words = text.split()
    total = sum(len(word) for word in words) + max(0, len(words) - 1)
    if not words or total == 0:
        return []
    out = []
    cursor = 0.0
    for word in words:
        share = len(word) / total
        out.append({
            "text": word,
            "x": x + w * cursor,
            "y": y,
            "w": w * share,
            "h": h,
        })
        cursor += share + (1 / total if total else 0)
    return out


EMAIL_RE = re.compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}")
URL_RE = re.compile(r"(?:https?://|www\.)[^\s,;]+", re.IGNORECASE)
PHONE_RE = re.compile(r"(?<!\w)\+?\d[\d\s().-]{6,}\d(?!\w)")
DATE_RE = re.compile(
    r"\b(?:\d{1,2}[/.-]\d{1,2}[/.-]\d{2,4}"
    r"|\d{4}-\d{2}-\d{2}"
    r"|\d{1,2}\s+(?:gennaio|febbraio|marzo|aprile|maggio|giugno|luglio|agosto|"
    r"settembre|ottobre|novembre|dicembre|january|february|march|april|may|june|"
    r"july|august|september|october|november|december)\s+\d{2,4})\b",
    re.IGNORECASE,
)
# Codici identificativi: gruppi alfanumerici con almeno una cifra e una
# lettera (es. "S230201340070D"). Evita date e numeri di telefono isolati.
CODE_RE = re.compile(r"\b(?=[A-Z0-9-]{6,30}\b)(?=[A-Z0-9-]*[A-Z])(?=[A-Z0-9-]*\d)[A-Z0-9][A-Z0-9-]{5,29}\b")


def _unique(items) -> list[str]:
    seen = set()
    out = []
    for item in items:
        key = item.lower()
        if key not in seen:
            seen.add(key)
            out.append(item)
    return out


def _extras(text: str) -> dict:
    """Campi aggiuntivi richiesti dal formato esteso (email, telefoni, ...)."""
    return {
        "emails": _unique(EMAIL_RE.findall(text)),
        "phones": _unique(match.group(0).strip() for match in PHONE_RE.finditer(text)),
        "urls": _unique(URL_RE.findall(text)),
        "dates": _unique(DATE_RE.findall(text)),
        "ids": _unique(CODE_RE.findall(text)),
    }


def recognize(request: dict) -> dict:
    lang = str(request.get("lang") or DEFAULT_LANG).lower()
    if lang not in LANGS:
        lang = DEFAULT_LANG
    image_b64 = request.get("image") or ""
    if not isinstance(image_b64, str) or not image_b64:
        return {"success": False, "error": "immagine mancante"}
    image = _decode(image_b64)
    if image is None:
        return {"success": False, "error": "immagine non valida (serve PNG o JPEG)"}

    height, width = image.shape[:2]
    if width < 2 or height < 2:
        return {"success": False, "error": "immagine troppo piccola"}

    results = _engine(lang).predict(image)

    words: list[dict] = []
    lines: list[str] = []
    for result in results:
        page = _page_json(result)
        boxes = _normalized_boxes(page["polys"], width, height)
        for text, score, box in zip(page["texts"], page["scores"], boxes):
            text = (text or "").strip()
            if not text or float(score) < MIN_SCORE:
                continue
            lines.append(text)
            words.extend(_split_line(text, box))

    text = "\n".join(lines)
    out = {
        "success": True,
        "text": text,
        "words": words,
        "engine": "paddleocr",
        "lang": lang,
    }
    out.update(_extras(text))
    return out


def main() -> int:
    """Ciclo richiesta/risposta finche' Rust non chiude stdin."""
    # Ping usato da Rust per sapere se il sidecar e' pronto senza caricare
    # i modelli: l'avvio a freddo di Paddle costa qualche secondo.
    for raw_line in sys.stdin:
        line = raw_line.strip()
        if not line:
            continue
        try:
            request = json.loads(line)
        except json.JSONDecodeError:
            response = {"success": False, "error": "richiesta JSON non valida"}
        else:
            if request.get("cmd") == "ping":
                response = {"success": True, "pong": True}
            elif request.get("cmd") == "quit":
                break
            else:
                try:
                    response = recognize(request)
                except Exception as error:  # qualunque guasto del motore
                    traceback.print_exc(file=sys.stderr)
                    response = {"success": False, "error": f"{type(error).__name__}: {error}"}
        _protocol_out.write(json.dumps(response, ensure_ascii=False) + "\n")
        _protocol_out.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
