$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Add-Type -AssemblyName System.IO.Compression.FileSystem
$root = Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $root

function Assert-ExitCode([string]$tool) {
    if ($LASTEXITCODE -ne 0) { throw "$tool failed ($LASTEXITCODE)" }
}

function Test-PrivateBytes([byte[]]$bytes) {
    # Latin-1 maps every byte to one character, including unaligned UTF-16 data.
    $raw = [Text.Encoding]::GetEncoding(28591)
    $image = $raw.GetString($bytes)
    $publicRepo = 'https://github.com/paisu-supai/hushcord'
    $terms = @($env:USERNAME, $env:USERPROFILE, $root, '.pdb', ('audio','context','system' -join '-'))
    foreach ($encoding in @([Text.Encoding]::UTF8, [Text.Encoding]::Unicode)) {
        for ($rule = 0; $rule -lt $terms.Count; $rule++) {
            $term = $terms[$rule]
            if (!$term) { throw 'Missing private string scan input' }
            $scan = $image
            if ($rule -eq 0) {
                # The public guide URL can contain the build user's name.
                $scan = $image.Replace($raw.GetString($encoding.GetBytes($publicRepo)), '')
            }
            foreach ($variant in @($term, $term.Replace('\','/'))) {
                $needle = $raw.GetString($encoding.GetBytes($variant))
                if ($scan.IndexOf($needle, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
                    throw "Private string or PDB reference in $($encoding.WebName) at scan rule $rule"
                }
            }
        }
        Write-Host "$($encoding.WebName) private byte matches = 0"
    }
}

function Get-Imports([byte[]]$bytes) {
    function Read-U16([int]$offset) { [BitConverter]::ToUInt16($bytes,$offset) }
    function Read-U32([int]$offset) { [BitConverter]::ToUInt32($bytes,$offset) }
    $pe = Read-U32 60
    $optional = $pe + 24
    if ((Read-U16 0) -ne 0x5a4d -or (Read-U32 $pe) -ne 0x4550 -or
        (Read-U16 ($pe+4)) -ne 0x8664 -or (Read-U16 $optional) -ne 0x20b) {
        throw 'Expected an x64 PE32+ executable'
    }
    $count = Read-U16 ($pe+6)
    $table = $optional + (Read-U16 ($pe+20))
    function Resolve-Rva([long]$rva) {
        for ($n = 0; $n -lt $count; $n++) {
            $section = $table + 40*$n
            $delta = $rva - (Read-U32 ($section+12))
            if ($delta -ge 0 -and $delta -lt (Read-U32 ($section+16))) {
                return $delta + (Read-U32 ($section+20))
            }
        }
        throw 'Invalid import RVA'
    }
    if ((Read-U32 ($optional+216)) -ne 0) { throw 'Unexpected delay imports' }
    $imports = Resolve-Rva (Read-U32 ($optional+120))
    $size = Read-U32 ($optional+124)
    for ($i = 0; $i+20 -le $size; $i += 20) {
        $name = Read-U32 ($imports+$i+12)
        if (!$name) { return }
        $offset = Resolve-Rva $name
        $end = [array]::IndexOf($bytes,[byte]0,[int]$offset)
        $dll = [Text.Encoding]::ASCII.GetString($bytes,$offset,$end-$offset)
        if ($dll -notmatch '^(advapi32|bcrypt|bcryptprimitives|combase|crypt32|gdi32|kernel32|ntdll|ole32|oleaut32|shell32|user32|userenv|ws2_32|api-ms-win-(core|crt)-[a-z0-9-]+)\.dll$') {
            throw "Unexpected DLL dependency: $dll"
        }
        $dll
    }
    throw 'Unterminated import table'
}

$commit = git rev-parse --verify HEAD
Assert-ExitCode git
if ($commit -notmatch '^[0-9a-f]{40}$') { throw 'Invalid Git commit' }
$compiler = rustc -V
Assert-ExitCode rustc
$hostInfo = rustc -vV
Assert-ExitCode rustc
$target = 'x86_64-pc-windows-msvc'
if ($hostInfo -notcontains "host: $target" -or $compiler -notmatch '^rustc \d' -or $env:CARGO_BUILD_TARGET) {
    throw 'Use a native x64 Windows MSVC Rust toolchain with no target override'
}
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
Assert-ExitCode vswhere
if (!$vs) { throw 'MSVC x64 build tools missing' }
$version = (Get-Content "$vs\VC\Auxiliary\Build\Microsoft.VCToolsVersion.default.txt" -Raw).Trim()
$bin = "$vs\VC\Tools\MSVC\$version\bin\Hostx64\x64"
foreach ($tool in 'cl.exe','link.exe') {
    $file = Get-Item "$bin\$tool"
    Write-Host "$tool $($file.VersionInfo.FileVersion)"
}
Write-Host "$commit | $target | $compiler | MSVC $version"
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=/home/builder"
$env:CARGO_ENCODED_RUSTFLAGS += [char]31 + '-Ctarget-feature=+crt-static' + [char]31 + '-Clink-arg=/DEBUG:NONE'
$env:CFLAGS = "/experimental:deterministic /pathmap:$env:USERPROFILE=X:"
$env:CARGO_TARGET_DIR = Join-Path $root 'target'
cargo build --release -j 2 --locked
Assert-ExitCode cargo

$name = 'hushcord'
$zipName = 'hushcord-windows-x64.zip'
$exe = Join-Path $root "target\release\$name.exe"
$bytes = [IO.File]::ReadAllBytes($exe)
Test-PrivateBytes $bytes
$imports = @(Get-Imports $bytes)
if (!$imports.Count) { throw 'Missing import table' }
Write-Host "Imports: $($imports -join ', ')"

$dist = Join-Path $root 'dist'
[void][IO.Directory]::CreateDirectory($dist)
$stage = Join-Path $dist ([guid]::NewGuid().ToString('N'))
$temp = "$stage.zip"
$zip = "$dist\$zipName"
[void][IO.Directory]::CreateDirectory($stage)
$allow = @("$name.exe",'LICENSE','README.md','README.en.md')
try {
    [IO.File]::WriteAllBytes("$stage\$name.exe",$bytes)
    foreach ($item in $allow[1..3]) { Copy-Item -LiteralPath "$root\$item" -Destination $stage }
    [IO.Compression.ZipFile]::CreateFromDirectory($stage,$temp)
    $archive = [IO.Compression.ZipFile]::OpenRead($temp)
    try {
        $entries = @($archive.Entries | ForEach-Object FullName)
        if ($entries.Count -ne 4 -or (Compare-Object $allow $entries -CaseSensitive)) { throw 'Unexpected ZIP contents' }
        Write-Host "Verified: $($entries -join ', ')"
    } finally { $archive.Dispose() }
    Move-Item -LiteralPath $temp -Destination $zip -Force
    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash
    Set-Content -LiteralPath "$dist\SHA256SUMS.txt" -Value "$hash  $zipName" -Encoding ASCII
    Write-Host "$((Get-Item $zip).Length) bytes | SHA-256 $hash"
} finally {
    if ((Test-Path -LiteralPath $temp -PathType Leaf) -and (Split-Path -Parent $temp) -eq $dist) {
        Remove-Item -LiteralPath $temp -Force
    }
    if ((Resolve-Path -LiteralPath $stage).Path -eq $stage -and (Split-Path -Parent $stage) -eq $dist) {
        Remove-Item -LiteralPath $stage -Recurse -Force
    }
}
