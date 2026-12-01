# Costruisce il sidecar OCR: genera la cartella "ocr" da copiare accanto a ToolsPDF.exe.
#
# Uso, dalla radice del repository:
#     powershell -ExecutionPolicy Bypass -File rust\ocr\build.ps1
#
# Parametri:
#     -Python <exe>   interprete di partenza (default: python)
#     -Clean          cancella ambiente e build precedenti e ricrea da zero
#     -Base <dir>     cartella di lavoro fuori dal repository (default: %LOCALAPPDATA%\ToolsPDF)
#     -OutDir <dir>   dove creare il pacchetto (default: <Base>\dist)
#
# Cosa fa:
#   1. crea un ambiente Python dedicato (solo la prima volta);
#   2. installa le versioni fissate in rust\ocr\requirements.txt;
#   3. impacchetta ocr.py con PyInstaller in modalita' onedir;
#   4. copia i modelli PP-OCRv5 nella cartella del pacchetto e prova un ping.
#
# Ambiente, build e pacchetto stanno fuori dal repository: sono oltre 2 GB e
# questa cartella e' sincronizzata da OneDrive.
# Risultato: <OutDir>\ocr\ocr.exe + ocr\_internal + ocr\models (~650 MB).
# La build richiede rete la prima volta, l'eseguibile prodotto no.

param(
    [string]$Python = "python",
    [switch]$Clean,
    [string]$Base = "",
    [string]$OutDir = ""
)

$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path          # rust\ocr
$models = Join-Path $here "models"

if (-not $Base) { $Base = Join-Path $env:LOCALAPPDATA "ToolsPDF" }
if (-not $OutDir) { $OutDir = Join-Path $Base "dist" }
$venv = Join-Path $Base "venv"
$venvPython = Join-Path $venv "Scripts\python.exe"
$work = Join-Path $Base "build"

# I tre modelli devono esserci: senza, Paddle proverebbe a scaricarli e offline
# si fermerebbe. Sono versioni mobile (20 MB in tutto), non le server.
$required = @("PP-OCRv5_mobile_det", "latin_PP-OCRv5_mobile_rec", "devanagari_PP-OCRv5_mobile_rec")
foreach ($name in $required) {
    if (-not (Test-Path (Join-Path $models $name))) {
        throw "Modello mancante: rust\ocr\models\$name"
    }
}

if ($Clean) {
    Remove-Item -Recurse -Force $venv -ErrorAction SilentlyContinue
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}

if (-not (Test-Path $venvPython)) {
    Write-Host "Creo l'ambiente Python in $venv"
    & $Python -m venv $venv
    if ($LASTEXITCODE -ne 0) {
        throw "Creazione dell'ambiente Python non riuscita (python non trovato?)"
    }
    # Il Python dello Store scrive in una cartella virtuale che gli altri processi
    # non vedono: in quel caso serve -Base con un percorso reale.
    if (-not (Test-Path $venvPython)) {
        throw "L'ambiente creato in $venv non e' visibile a PowerShell (Python virtualizzato). Rilancia con -Base C:\ToolsPDF-ocr"
    }
}

Write-Host "Installo le dipendenze"
$requirements = Join-Path $here "requirements.txt"
# uv, se c'e', installa in pochi secondi ed entra anche negli ambienti creati da
# uv (che non hanno pip). Altrimenti si usa pip dell'ambiente.
if (Get-Command uv -ErrorAction SilentlyContinue) {
    & uv pip install --python $venvPython --requirement $requirements
    $installed = $LASTEXITCODE -eq 0
} else {
    & $venvPython -m pip install --disable-pip-version-check --quiet --upgrade pip
    & $venvPython -m pip install --disable-pip-version-check --requirement $requirements
    $installed = $LASTEXITCODE -eq 0
}
if (-not $installed) {
    throw "Installazione delle dipendenze non riuscita"
}

# PyInstaller con --collect-all raccoglie i dati di paddlex, paddleocr e paddle
# (modelli interni, liste di caratteri, librerie native). --copy-metadata serve
# perche' paddlex interroga importlib.metadata per l'extra "ocr-core": senza i
# metadati il pacchetto parte ma la pipeline fallisce con DependencyError.
$arguments = @(
    "--noconfirm",
    "--clean",
    "--console",
    "--onedir",
    "--name", "ocr",
    "--distpath", $OutDir,
    "--workpath", $work,
    "--specpath", $work,
    "--collect-all", "paddlex",
    "--collect-all", "paddleocr",
    "--collect-all", "paddle"
)
foreach ($package in @("paddlex", "paddleocr", "paddlepaddle", "imagesize", "opencv-contrib-python",
                       "pyclipper", "pypdfium2", "python-bidi", "shapely")) {
    $arguments += @("--copy-metadata", $package)
}
$arguments += (Join-Path $here "ocr.py")

Write-Host "Impacchetto con PyInstaller"
& $venvPython -m PyInstaller @arguments
if ($LASTEXITCODE -ne 0) {
    throw "PyInstaller non riuscito"
}

$target = Join-Path $OutDir "ocr"
Copy-Item -Recurse -Force $models (Join-Path $target "models")
Copy-Item -Force (Join-Path $here "requirements.txt") $target

$size = (Get-ChildItem $target -Recurse -File | Measure-Object Length -Sum).Sum
Write-Host ("Pacchetto pronto: {0} ({1:N0} MB)" -f $target, ($size / 1MB))

# Ping: verifica che l'eseguibile si avvii e risponda sul protocollo JSON.
$answer = '{"cmd":"ping"}' | & (Join-Path $target "ocr.exe")
if ($answer -notmatch '"pong"') {
    throw "L'eseguibile non risponde al ping: $answer"
}
Write-Host "Ping riuscito. Copia la cartella ocr accanto a ToolsPDF.exe."
