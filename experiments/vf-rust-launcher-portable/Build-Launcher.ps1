param(
    [Parameter(Mandatory=$true)]
    [ValidatePattern('^1\.0\.[1-9][0-9]{0,4}$')]
    [string]$Version
)

$ErrorActionPreference = 'Stop'
$revision = [version]$Version
if ($revision -lt [version]'1.0.15' -or $revision.Build -gt 65535) {
    throw 'La versione del launcher deve essere compresa tra 1.0.15 e 1.0.65535.'
}
$project = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$source = [IO.Path]::GetFullPath($PSScriptRoot)
if ($source -ne (Join-Path $project 'experiments\vf-rust-launcher-portable')) {
    throw 'Directory del launcher fuori dal progetto.'
}
New-Item -ItemType Directory -Force -Path (Join-Path $source '.runtime') | Out-Null
foreach ($directory in @($project, (Split-Path -Parent $source), $source, (Join-Path $source '.runtime'))) {
    $item = Get-Item -LiteralPath $directory -Force
    if (-not $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Percorso non utilizzabile: $directory"
    }
}
$runtime = Join-Path $source '.runtime'
$build = Join-Path $runtime ('launcher-v' + $Version.Replace('.', ''))
$app = Join-Path $build 'Programma'
if (Test-Path -LiteralPath $build) { throw "La build esiste già: $build" }
New-Item -ItemType Directory -Path $build, (Join-Path $build 'tmp') | Out-Null
$env:TEMP = Join-Path $build 'tmp'
$env:TMP = $env:TEMP
$env:TMPDIR = $env:TEMP
$env:DOTNET_CLI_HOME = Join-Path $build 'dotnet-home'
$env:DOTNET_NOLOGO = '1'
$env:DOTNET_CLI_TELEMETRY_OPTOUT = '1'
$env:DOTNET_ADD_GLOBAL_TOOLS_TO_PATH = '0'
$env:MSBUILDDISABLENODEREUSE = '1'
$env:NUGET_PACKAGES = Join-Path $runtime 'nuget-packages'
$env:NUGET_HTTP_CACHE_PATH = Join-Path $build 'nuget-http'
if ((Get-Item -LiteralPath $env:NUGET_PACKAGES -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
    throw 'La cache pacchetti locale è un collegamento.'
}
Push-Location -LiteralPath $build
try {
    $projectFile = Join-Path $source 'VoiceFollowing.Experimental.csproj'
    $config = Join-Path $source 'NuGet.Config'
    & dotnet publish $projectFile --configuration Release --runtime win-x64 --self-contained --output $app --configfile $config "-p:Version=$Version" "-p:BaseIntermediateOutputPath=$build\obj/" "-p:BaseOutputPath=$build\bin/" '-p:UseSharedCompilation=false'
    if ($LASTEXITCODE -ne 0) { throw 'Compilazione del programma Windows non riuscita.' }

    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    $vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if (-not $vs) { throw 'Visual Studio Build Tools x64 assente.' }
    $vcvars = Join-Path $vs 'VC\Auxiliary\Build\vcvars64.bat'
    $main = Join-Path $source 'FrontLauncher.c'
    $resources = Join-Path $source 'FrontLauncher.rc'
    $header = @"
#define VF_VERSION_COMPONENTS $($revision.Major),$($revision.Minor),$($revision.Build),0
#define VF_VERSION_TEXT "$Version"
"@
    [IO.File]::WriteAllText((Join-Path $build 'FrontLauncherVersion.h'), $header + [Environment]::NewLine, [Text.Encoding]::ASCII)
    $command = ('call "{0}" >nul && rc /nologo /i "{1}" /fo VoiceFollowing.res "{2}" && cl /nologo /W4 /WX /O2 /MT /utf-8 /Fe:VoiceFollowing.exe "{3}" VoiceFollowing.res user32.lib /link /SUBSYSTEM:WINDOWS' -f $vcvars, $build, $resources, $main)
    & cmd.exe /d /c $command
    if ($LASTEXITCODE -ne 0) { throw 'Compilazione di VoiceFollowing.exe non riuscita.' }
    [pscustomobject]@{
        FrontLauncher = Join-Path $build 'VoiceFollowing.exe'
        LauncherPath = $app
    }
} finally {
    Pop-Location
}
