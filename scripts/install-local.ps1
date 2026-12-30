$ErrorActionPreference = 'Stop'
$source = Join-Path $PSScriptRoot '..\target\release\dictation-discord-mute.exe'
$directory = Join-Path $env:LOCALAPPDATA 'Programs\dictation-discord-mute'
$destination = Join-Path $directory 'dictation-discord-mute.exe'
if (!(Test-Path -LiteralPath $source -PathType Leaf)) { throw 'Build the release binary first.' }
New-Item -ItemType Directory -Path $directory -Force | Out-Null
$staged = Join-Path $directory ("stage-{0}.exe" -f [guid]::NewGuid())
try {
    Copy-Item -LiteralPath $source -Destination $staged
    if ((Get-FileHash -LiteralPath $staged).Hash -ne (Get-FileHash -LiteralPath $source).Hash) {
        throw 'Copy verification failed.'
    }
    $check = Start-Process -FilePath $staged -ArgumentList '--check-integrity' -Wait -PassThru -WindowStyle Hidden
    if ($check.ExitCode -ne 0) { throw 'The installed process requires Medium integrity or higher.' }
    if ([IO.File]::Exists($destination)) {
        [IO.File]::Replace($staged, $destination, [System.Management.Automation.Language.NullString]::Value)
    } else {
        [IO.File]::Move($staged, $destination)
    }
} finally {
    if ([IO.File]::Exists($staged)) { Remove-Item -LiteralPath $staged }
}
Get-Item -LiteralPath $destination
