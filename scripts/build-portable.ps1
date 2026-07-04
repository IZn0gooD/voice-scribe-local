#requires -Version 5.1
<#
.SYNOPSIS
  Build release Tauri puis assemble un dossier portable (exe + DLL + models/).

.PARAMETER ModelPath
  Chemin local vers un fichier ggml-*.bin (copié dans models/ du dossier portable).

.PARAMETER ModelUrl
  URL de téléchargement direct (ex. lien resolve Hugging Face vers ggml-tiny.bin).

.PARAMETER ExpectedSha256
  Hash SHA256 attendu (hex, avec ou sans espaces). Recommandé si -ModelUrl.

.PARAMETER SkipNpmInstall
  Ne pas exécuter npm ci / npm install.

.PARAMETER SkipModel
  Ne pas copier de modèle ; le dossier models/ sera vide (à remplir à la main).
  Comportement identique si vous lancez le script sans -ModelPath ni -ModelUrl (avertissement affiché).

.PARAMETER Zip
  Produire en plus dist-portable/<OutputName>.zip

.PARAMETER OutputName
  Nom du sous-dossier sous dist-portable/ (défaut : VoiceScribeLocal).
#>
param(
    [string]$ModelPath,
    [string]$ModelUrl,
    [string]$ExpectedSha256,
    [switch]$SkipNpmInstall,
    [switch]$SkipModel,
    [switch]$Zip,
    [string]$OutputName = "VoiceScribeLocal"
)

$ErrorActionPreference = "Stop"

function Normalize-Sha256([string]$s) {
    return ($s -replace '\s', '').ToUpperInvariant()
}

function Assert-FileSha256 {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][string]$ExpectedHex
    )
    $exp = Normalize-Sha256 $ExpectedHex
    if ([string]::IsNullOrWhiteSpace($exp)) { return }
    $got = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash
    if ($got -ne $exp) {
        throw "SHA256 incorrect pour $Path : obtenu $got, attendu $exp"
    }
}

$Root = Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $Root

$exeName = "voice-scribe-local.exe"
# Résolu via `cargo metadata` plutôt que hardcodé sur `src-tauri\target\release` :
# ce projet redirige `target-dir` vers un chemin court hors de l'arbre du repo
# (cf. src-tauri/.cargo/config.toml) pour contourner la limite MAX_PATH de
# Windows rencontrée en compilant whisper-rs avec la feature `vulkan`.
# La découverte de `.cargo/config.toml` par Cargo dépend du répertoire courant
# au moment de l'appel, pas de `--manifest-path` : on doit donc exécuter
# `cargo metadata` depuis `src-tauri/` pour que la même redirection de
# target-dir soit prise en compte que lors du build réel.
Push-Location (Join-Path $Root "src-tauri")
try {
    $metadataJson = cargo metadata --format-version 1 --no-deps
    if ($LASTEXITCODE -ne 0) { throw "cargo metadata a échoué (code $LASTEXITCODE)." }
}
finally {
    Pop-Location
}
$targetDirectory = ($metadataJson | ConvertFrom-Json).target_directory
$ReleaseDir = Join-Path $targetDirectory "release"
$DistRoot = Join-Path $Root "dist-portable"
$OutDir = Join-Path $DistRoot $OutputName
$ModelsOut = Join-Path $OutDir "models"
$StagingDir = Join-Path $Root ".portable-staging"

if (-not $SkipNpmInstall) {
    if (Test-Path -LiteralPath (Join-Path $Root "package-lock.json")) {
        npm ci
    }
    else {
        npm install
    }
    if ($LASTEXITCODE -ne 0) { throw "npm install/ci a échoué (code $LASTEXITCODE)." }
}

$resolvedModel = $null
if (-not $SkipModel) {
    if ($ModelPath -and $ModelUrl) {
        throw "Utilisez soit -ModelPath soit -ModelUrl, pas les deux."
    }
    if ($ModelPath) {
        if (-not (Test-Path -LiteralPath $ModelPath)) {
            throw "ModelPath introuvable : $ModelPath"
        }
        $resolvedModel = (Resolve-Path -LiteralPath $ModelPath).Path
    }
    elseif ($ModelUrl) {
        $uri = [Uri]$ModelUrl
        $leaf = [System.IO.Path]::GetFileName($uri.AbsolutePath)
        if ([string]::IsNullOrWhiteSpace($leaf) -or $leaf -eq "/") {
            $leaf = "ggml-tiny.bin"
        }
        if (-not (Test-Path -LiteralPath $StagingDir)) {
            New-Item -ItemType Directory -Force -Path $StagingDir | Out-Null
        }
        $StagingModel = Join-Path $StagingDir $leaf
        Write-Host "Téléchargement du modèle..."
        Invoke-WebRequest -Uri $ModelUrl -OutFile $StagingModel -UseBasicParsing
        $resolvedModel = $StagingModel
    }
    else {
        Write-Warning (
            "Aucun modèle fourni (-ModelPath / -ModelUrl). Le dossier portable sera créé sans .bin dans models/. " +
            "Copiez un ggml-*.bin vous-même ou relancez avec -ModelPath ou -ModelUrl. " +
            "Utilisez -SkipModel pour masquer cet avertissement."
        )
    }

    if ($resolvedModel) {
        if ($ExpectedSha256) {
            Assert-FileSha256 -Path $resolvedModel -ExpectedHex $ExpectedSha256
        }
        elseif ($ModelUrl) {
            Write-Warning "Aucun -ExpectedSha256 : intégrité du téléchargement non vérifiée."
        }
    }
    elseif ($ExpectedSha256) {
        Write-Warning "-ExpectedSha256 ignoré : aucun fichier modèle à vérifier (-ModelPath / -ModelUrl manquants)."
    }
}

Write-Host "Build Tauri release..."
# --no-bundle : on ne veut que l'exe brut + DLL pour le dossier portable, pas
# les installeurs MSI/NSIS (plus long, et nécessite WiX/NSIS installés).
npm run tauri build -- --no-bundle
if ($LASTEXITCODE -ne 0) { throw "npm run tauri build a échoué (code $LASTEXITCODE)." }

$exeSrc = Join-Path $ReleaseDir $exeName
if (-not (Test-Path -LiteralPath $exeSrc)) {
    throw "Exécutable introuvable : $exeSrc"
}

if (Test-Path -LiteralPath $OutDir) {
    Remove-Item -LiteralPath $OutDir -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
New-Item -ItemType Directory -Force -Path $ModelsOut | Out-Null

Copy-Item -LiteralPath $exeSrc -Destination $OutDir
# `voice_scribe_local_lib.dll` est un sous-produit du crate-type `cdylib`
# (cf. src-tauri/Cargo.toml) : l'exe statique ne le charge jamais au runtime,
# l'inclure ne ferait qu'alourdir le dossier portable de plusieurs dizaines
# de Mo pour rien.
Get-ChildItem -LiteralPath $ReleaseDir -Filter "*.dll" -File |
    Where-Object { $_.Name -ne "voice_scribe_local_lib.dll" } |
    ForEach-Object {
        Copy-Item -LiteralPath $_.FullName -Destination $OutDir
    }

if ($resolvedModel) {
    $destName = Split-Path -Leaf $resolvedModel
    Copy-Item -LiteralPath $resolvedModel -Destination (Join-Path $ModelsOut $destName)
}

Write-Host "Dossier portable : $OutDir"

if ($Zip) {
    $zipPath = Join-Path $DistRoot "$OutputName.zip"
    if (Test-Path -LiteralPath $zipPath) {
        Remove-Item -LiteralPath $zipPath -Force
    }
    Compress-Archive -LiteralPath $OutDir -DestinationPath $zipPath
    Write-Host "Archive : $zipPath"
}
