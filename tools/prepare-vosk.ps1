# SPDX-FileCopyrightText: 2026 Voice Following Project contributors
# SPDX-License-Identifier: GPL-3.0-only
[CmdletBinding()]
param(
    [string]$ProjectRoot = 'H:\VoiceFollowing'
)

$ErrorActionPreference = 'Stop'

$cacheRoot = Join-Path $ProjectRoot '.cache\vosk'
$wheelRoot = Join-Path $cacheRoot 'wheel'
$modelsRoot = Join-Path $ProjectRoot 'models'
$modelRoot = Join-Path $modelsRoot 'vosk-model-small-it-0.22'
$wheel = Join-Path $cacheRoot 'vosk-0.3.45-py3-none-win_amd64.whl'
$modelZip = Join-Path $cacheRoot 'vosk-model-small-it-0.22.zip'
$license = Join-Path $cacheRoot 'VOSK-COPYING'

$wheelUrl = 'https://files.pythonhosted.org/packages/c0/4c/deb0861f7da9696f8a255f1731bb73e9412cca29c4b3888a3fcb2a930a59/vosk-0.3.45-py3-none-win_amd64.whl'
$modelUrl = 'https://alphacephei.com/vosk/models/vosk-model-small-it-0.22.zip'
$licenseUrl = 'https://raw.githubusercontent.com/alphacep/vosk-api/v0.3.45/COPYING'
$wheelSha256 = '6994DDC68556C7E5730C3B6F6BAD13320E3519B13CE3ED2AA25A86724E7C10AC'
$modelSha256 = '9EC65E75861D1C6C2E457CCCD932705340DCDF233F5B239F00733B4DE0BF3267'
$licenseSha256 = 'BB618AF833C817AB01C1564BD3EC75BA4B4F9CF30910A4A2168E30A674EE8CC6'

foreach ($directory in @($cacheRoot, $modelsRoot)) {
    if (-not (Test-Path -LiteralPath $directory)) {
        New-Item -ItemType Directory -Path $directory | Out-Null
    }
}

function Get-PinnedFile {
    param([string]$Path, [string]$Url, [string]$Sha256)
    if (-not (Test-Path -LiteralPath $Path)) {
        & curl.exe --fail --location --retry 3 --output $Path $Url
        if ($LASTEXITCODE -ne 0) { throw "Download fallito: $Url" }
    }
    $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash
    if ($actual -ne $Sha256) {
        throw "SHA-256 non valido per $Path. Atteso $Sha256, trovato $actual"
    }
}

Get-PinnedFile -Path $wheel -Url $wheelUrl -Sha256 $wheelSha256
Get-PinnedFile -Path $modelZip -Url $modelUrl -Sha256 $modelSha256
Get-PinnedFile -Path $license -Url $licenseUrl -Sha256 $licenseSha256

if (-not (Test-Path -LiteralPath (Join-Path $wheelRoot 'vosk\libvosk.dll'))) {
    if (-not (Test-Path -LiteralPath $wheelRoot)) {
        New-Item -ItemType Directory -Path $wheelRoot | Out-Null
    }
    & tar.exe -xf $wheel -C $wheelRoot
    if ($LASTEXITCODE -ne 0) { throw 'Estrazione wheel Vosk fallita.' }
}

if (-not (Test-Path -LiteralPath (Join-Path $modelRoot 'am\final.mdl'))) {
    & tar.exe -xf $modelZip -C $modelsRoot
    if ($LASTEXITCODE -ne 0) { throw 'Estrazione modello Vosk fallita.' }
}

$runtimeRoot = Join-Path $wheelRoot 'vosk'
$runtimeFiles = @('libvosk.dll', 'libgcc_s_seh-1.dll', 'libstdc++-6.dll', 'libwinpthread-1.dll')
foreach ($file in $runtimeFiles) {
    if (-not (Test-Path -LiteralPath (Join-Path $runtimeRoot $file))) {
        throw "Runtime Vosk incompleto: $file"
    }
}

$modelFiles = Get-ChildItem -LiteralPath $modelRoot -Recurse -File
if ($modelFiles.Count -lt 10) { throw 'Modello Vosk estratto incompleto.' }

Write-Host "VOSK-PREPARE-PASS runtime=$runtimeRoot model=$modelRoot" -ForegroundColor Green
