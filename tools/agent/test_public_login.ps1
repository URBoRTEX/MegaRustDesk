param(
    [Parameter(Mandatory)][string]$BuildRoot,
    [switch]$Live
)
$ErrorActionPreference = 'Stop'
$BuildRoot = (Resolve-Path -LiteralPath $BuildRoot).Path
$release = Join-Path $BuildRoot 'target\release'
$deps = Join-Path $release 'deps'
$fingerprints = Join-Path $release '.fingerprint'
$metadata = Get-ChildItem -LiteralPath $fingerprints -Directory -Filter 'rustdesk-*' |
    ForEach-Object { Get-ChildItem -LiteralPath $_.FullName -File -Filter 'lib-librustdesk.json' } |
    Sort-Object LastWriteTime -Descending | Select-Object -First 1
if (!$metadata) { throw 'Build the RustDesk release dependencies before running the login fixture' }
$fingerprint = Get-Content -LiteralPath $metadata.FullName -Raw

# Resolve the same crate instances as the release, including reqwest's serde_json and url.
$externs = @()
foreach ($crate in @('reqwest', 'url', 'serde_json', 'sha2', 'lazy_static', 'winapi')) {
    $match = [regex]::Match($fingerprint, ('"' + $crate + '",false,(\d+)'))
    if (!$match.Success) { throw "Missing release dependency fingerprint for $crate" }
    $bytes = [BitConverter]::GetBytes([uint64]::Parse($match.Groups[1].Value))
    $hash = [BitConverter]::ToString($bytes).Replace('-', '').ToLowerInvariant()
    $directory = Get-ChildItem -LiteralPath $fingerprints -Directory -Filter "$crate-*" |
        Where-Object {
            $marker = Join-Path $_.FullName "lib-$crate"
            (Test-Path -LiteralPath $marker -PathType Leaf) -and
                (Get-Content -LiteralPath $marker -Raw).Trim() -eq $hash
        } | Select-Object -First 1
    if (!$directory) { throw "Missing compiled release dependency $crate" }
    $library = Join-Path $deps ('lib' + $directory.Name + '.rlib')
    if (!(Test-Path -LiteralPath $library -PathType Leaf)) { throw "Missing release library $crate" }
    $externs += @('--extern', "$crate=$library")
}
$ring = Get-ChildItem -LiteralPath (Join-Path $release 'build') -Directory -Filter 'ring-*' |
    ForEach-Object { Get-ChildItem -LiteralPath $_.FullName -Filter '*.lib' -Recurse } |
    Select-Object -ExpandProperty DirectoryName -Unique
$windowsImports = Get-Item -Path (Join-Path $BuildRoot 'toolchain\cargo\registry\src\*\windows_x86_64_msvc-*\lib') |
    Select-Object -ExpandProperty FullName
foreach ($directory in (@($ring) + @($windowsImports))) { $externs += @('-L', "native=$directory") }

$staging = Join-Path $BuildRoot '.agent-build'
$stagingItem = Get-Item -LiteralPath $staging -Force
if (!$stagingItem.PSIsContainer -or $stagingItem.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
    throw 'The login fixture requires a local .agent-build directory'
}
$scratch = [IO.Path]::GetFullPath((Join-Path $staging ('login-protocol-' + [guid]::NewGuid())))
if ([IO.Path]::GetDirectoryName($scratch) -ne $staging -or (Test-Path -LiteralPath $scratch)) {
    throw 'Invalid login fixture scratch directory'
}
$tempRoot = Join-Path $BuildRoot 'temp'
if (!(Test-Path -LiteralPath $tempRoot -PathType Container)) { throw 'Missing release temp directory' }
$oldTemp = $env:TEMP
$oldTmp = $env:TMP
$oldCoordinator = $env:RENDEZVOUS_SERVER
New-Item -ItemType Directory -Path $scratch | Out-Null
$exe = Join-Path $scratch 'test_public_login.exe'
$source = Join-Path $PSScriptRoot 'test_public_login.rs'
$buildVerified = $false
try {
    $env:TEMP = $tempRoot
    $env:TMP = $tempRoot
    $env:RENDEZVOUS_SERVER = $null
    & rustc +1.75.0 --edition 2021 --cfg test --cfg public_login_standalone -C panic=abort -C lto=thin -C opt-level=1 $source -L "dependency=$deps" @externs -o $exe
    if ($LASTEXITCODE -ne 0) { throw 'Public login fixture failed to compile' }
    & $exe
    if ($LASTEXITCODE -ne 0) { throw 'Public login fixture failed' }
    $buildVerified = $true
    if ($Live) {
        $uuid = [Convert]::ToBase64String([guid]::NewGuid().ToByteArray())
        & $exe --live $uuid
        if ($LASTEXITCODE -ne 0) { throw 'The unauthenticated official smoke check did not confirm a pending poll' }
    }
} finally {
    $env:TEMP = $oldTemp
    $env:TMP = $oldTmp
    $env:RENDEZVOUS_SERVER = $oldCoordinator
    $resolvedScratch = (Resolve-Path -LiteralPath $scratch).Path
    if ($resolvedScratch -ne $scratch -or (Get-Item -LiteralPath $resolvedScratch).Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
        throw 'Public login fixture cleanup requires its local scratch directory'
    }
    foreach ($item in (Get-ChildItem -LiteralPath $resolvedScratch -Force)) {
        if ($item.PSIsContainer -or $item.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
            throw 'Unexpected entry in public login fixture scratch directory'
        }
        Remove-Item -LiteralPath $item.FullName -Force
    }
    Remove-Item -LiteralPath $resolvedScratch
    if (Test-Path -LiteralPath $resolvedScratch) { throw 'Public login fixture cleanup failed' }
    Write-Output "buildVerified=$buildVerified cleanupCompleted=True"
}
