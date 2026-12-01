# Pubblica una nuova versione di Tools PDF su GitHub.
# Prima alzare "version" in rust/Cargo.toml, fare commit e push. Poi:
#   powershell -File release.ps1 -Notes "cosa cambia"
# Esegue i test, compila, scrive version.txt (versione + SHA-256 dell'exe) e crea la release vX.Y.Z.
# Le barre gia' installate leggono version.txt dall'ultima release e propongono l'aggiornamento.
# Solo test, compilazione e copia accanto al progetto, senza pubblicare:
#   powershell -File release.ps1 -BuildOnly
# Il motore OCR si cerca in dist\ocr del progetto, in %LOCALAPPDATA%\ToolsPDF\dist\ocr
# e in C:\ToolsPDF-ocr\dist\ocr (la cartella usata da rust\ocr\build.ps1 -Base C:\ToolsPDF-ocr).
# Con -OcrDir si indica un percorso preciso.
param([string]$Notes = "", [switch]$BuildOnly, [string]$OcrDir = "")
# Non "Stop": in PowerShell 5.1 cargo, git e gh scrivono su stderr anche quando riescono.
# Gli errori si controllano con $LASTEXITCODE.
$ErrorActionPreference = "Continue"

$repo = "mich-de/ToolsPDF"
$root = $PSScriptRoot
$rust = Join-Path $root "rust"
$match = Select-String -Path (Join-Path $rust "Cargo.toml") -Pattern '^version = "(.+)"' | Select-Object -First 1
$version = $match.Matches[0].Groups[1].Value

# Cartella del sidecar OCR gia' costruita, oppure $null se non c'e'.
function Find-Ocr {
    $candidates = @($OcrDir, (Join-Path $root "dist\ocr"), (Join-Path (Join-Path $env:LOCALAPPDATA "ToolsPDF") "dist\ocr"), "C:\ToolsPDF-ocr\dist\ocr")
    foreach ($dir in $candidates) {
        if ($dir -and (Test-Path (Join-Path $dir "ocr.exe"))) { return $dir }
    }
    return $null
}

$llvm = Get-ChildItem (Join-Path $env:USERPROFILE ".llvm-mingw") -Directory | Select-Object -First 1
$env:PATH = (Join-Path $env:USERPROFILE ".cargo\bin") + ";" + (Join-Path $llvm.FullName "bin") + ";" + $env:PATH

# Nessun percorso del PC di chi compila nell'exe: le librerie vi lasciano i percorsi dei sorgenti
# (con il nome utente) per i messaggi interni. Stessi flag di rust/.cargo/config.toml, piu' la
# rimappatura; la variabile d'ambiente prende il posto dei flag del file di configurazione.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE ".cargo" }
$flags = @("-C", "target-feature=+crt-static", "-C", "link-arg=-static", "--remap-path-prefix=$cargoHome=cargo", "--remap-path-prefix=$root=src", "--remap-path-prefix=$env:USERPROFILE=user")
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f

if (-not $BuildOnly) {
    if (git -C $root status --porcelain) { throw "Ci sono modifiche non salvate in git: fare commit prima della release." }
    gh release view "v$version" --repo $repo 2>$null | Out-Null
    if ($LASTEXITCODE -eq 0) { throw "La release v$version esiste gia': alzare la versione in rust/Cargo.toml." }
}

Push-Location $rust
try {
    cargo test
    if ($LASTEXITCODE -ne 0) { throw "Test falliti." }
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "Compilazione fallita." }
} finally {
    Pop-Location
}

$built = Join-Path $rust "target\x86_64-pc-windows-gnullvm\release\toolspdf.exe"
# Controllo finale: il nome utente non deve comparire nell'exe.
$bytes = [IO.File]::ReadAllBytes($built)
$text = [Text.Encoding]::ASCII.GetString($bytes)
if ($text.Contains($env:USERNAME)) { throw "L'exe contiene ancora il nome utente $($env:USERNAME): controllare --remap-path-prefix." }
$out = Join-Path $rust "target\release-assets"
New-Item -ItemType Directory -Force $out | Out-Null
$exe = Join-Path $out "ToolsPDF.exe"
Copy-Item $built $exe -Force -ErrorAction Stop
# La copia accanto al progetto fallisce se quella barra e' aperta: non blocca la release.
try {
    Copy-Item $built (Join-Path $root "ToolsPDF.exe") -Force -ErrorAction Stop
    # Motore OCR accanto alla barra, se e' gia' stato costruito.
    $ocrLocal = Find-Ocr
    if ($ocrLocal) {
        Remove-Item -Recurse -Force (Join-Path $root "ocr") -ErrorAction SilentlyContinue
        Copy-Item -Recurse $ocrLocal (Join-Path $root "ocr")
    }
} catch {
    Write-Warning "ToolsPDF.exe del progetto in uso: non aggiornato. Chiudere la barra e ricopiare da $exe"
}
if ($BuildOnly) {
    Write-Output "Compilato $version senza pubblicare: $exe"
    return
}
$hash = (Get-FileHash $exe -Algorithm SHA256).Hash.ToLower()
$versionFile = Join-Path $out "version.txt"
[IO.File]::WriteAllText($versionFile, "$version`r`n$hash`r`n")

# Pacchetto portatile: ToolsPDF.exe + cartella ocr (motore PaddleOCR). Si crea solo
# se il sidecar e' stato costruito con rust\ocr\build.ps1.
$assets = @($exe, $versionFile)
$ocr = Find-Ocr
if ($ocr) {
    $zip = Join-Path $out "ToolsPDF-$version-portable.zip"
    Remove-Item $zip -Force -ErrorAction SilentlyContinue
    $stage = Join-Path $out "portable"
    Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force $stage | Out-Null
    Copy-Item $exe (Join-Path $stage "ToolsPDF.exe") -Force
    Copy-Item -Recurse $ocr (Join-Path $stage "ocr")
    # Compress-Archive gestisce a fatica 650 MB: si usa lo zip del sistema, silenzioso.
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::CreateFromDirectory($stage, $zip, [IO.Compression.CompressionLevel]::Optimal, $false)
    Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
    Write-Output ("Pacchetto portatile: {0} ({1:N0} MB)" -f $zip, ((Get-Item $zip).Length / 1MB))
    $assets += $zip
}

if (-not $Notes) { $Notes = "Tools PDF $version" }
git -C $root push
if ($LASTEXITCODE -ne 0) { throw "git push non riuscito." }
gh release create "v$version" @assets --repo $repo --title "Tools PDF $version" --notes $Notes
if ($LASTEXITCODE -ne 0) { throw "Creazione della release non riuscita." }
Write-Output "Pubblicata v$version (SHA-256 $hash)"
