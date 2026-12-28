param(
    [Parameter(Mandatory)][string]$BuildRoot,
    [switch]$Baseline
)
$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$BuildRoot = (Resolve-Path -LiteralPath $BuildRoot).Path
$dll = (Resolve-Path (Join-Path $BuildRoot 'toolchain\sciter.dll')).Path
$deps = Join-Path $BuildRoot 'target\release\deps'
$library = Get-ChildItem -LiteralPath $deps -Filter 'libsciter-*.rlib' -ErrorAction SilentlyContinue |
    Sort-Object LastWriteTime -Descending | Select-Object -First 1
$staging = Join-Path $BuildRoot '.agent-build'
$scratch = [IO.Path]::GetFullPath((Join-Path $staging ('login-ui-' + [guid]::NewGuid())))
$source = Join-Path $PSScriptRoot 'test_public_login_ui.rs'
$exe = Join-Path $scratch 'test_public_login_ui.exe'
$testArgs = @($dll)
if ($Baseline) { $testArgs += '--baseline' }

if ((Test-Path -LiteralPath $staging) -and (Get-Item -LiteralPath $staging).Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
    throw 'Public login fixture requires a local .agent-build directory'
}
New-Item -ItemType Directory -Path $scratch | Out-Null
Push-Location $repoRoot
try {
    if ($library) {
        & rustc +1.75.0 --edition 2021 -C panic=abort -C opt-level=1 $source -L ('dependency=' + $deps) --extern ('sciter=' + $library.FullName) -o $exe
        if ($LASTEXITCODE -ne 0) { throw 'Public login fixture did not compile' }
    } else {
        # Rebuild the fixture with the release's pinned Sciter sources, using the local Cargo cache.
        $cargoCache = Join-Path $BuildRoot 'toolchain\cargo'
        $sciterRef = [regex]::Match((Get-Content -LiteralPath 'Cargo.lock' -Raw), 'rustdesk-org/rust-sciter\?branch=dyn#([a-f0-9]{7})').Groups[1].Value
        if (!$sciterRef) { throw 'Missing pinned Sciter revision in Cargo.lock' }
        $sciter = Get-Item -Path (Join-Path $cargoCache "git\checkouts\rust-sciter-*\$sciterRef\src\lib.rs") |
            Select-Object -First 1
        $dependencies = [ordered]@{}
        foreach ($name in @('libc', 'lazy_static')) {
            $version = [regex]::Match((Get-Content -LiteralPath 'Cargo.lock' -Raw), "name = `"$name`"\r?\nversion = `"([^`"]+)`"").Groups[1].Value
            if (!$version) { throw "Missing pinned $name version in Cargo.lock" }
            $manifest = Get-Item -Path (Join-Path $cargoCache "registry\src\*\$name-$version\Cargo.toml") |
                Select-Object -First 1
            if (!$manifest) { throw "Missing cached $name $version" }
            $dependencies[$name] = $manifest.DirectoryName.Replace('\', '/')
        }
        if (!$sciter) { throw 'Missing pinned Sciter source cache' }
        $sciterDir = Join-Path $scratch 'sciter'
        New-Item -ItemType Directory -Path $sciterDir | Out-Null
        $sciterSource = $sciter.FullName.Replace('\', '/')
        @"
[package]
name = "sciter-rs"
version = "0.5.57"
[lib]
name = "sciter"
path = "$sciterSource"
[features]
default = ["dynamic"]
dynamic = []
[dependencies]
libc = { path = "$($dependencies.libc)" }
lazy_static = { path = "$($dependencies.lazy_static)" }
"@ | Set-Content -LiteralPath (Join-Path $sciterDir 'Cargo.toml') -Encoding UTF8
        $testSource = $source.Replace('\', '/')
        $manifestPath = Join-Path $scratch 'Cargo.toml'
        @"
[package]
name = "test_public_login_ui"
version = "0.0.0"
edition = "2021"
[[bin]]
name = "test_public_login_ui"
path = "$testSource"
[dependencies]
sciter-rs = { path = "sciter" }
[profile.release]
panic = "abort"
[workspace]
"@ | Set-Content -LiteralPath $manifestPath -Encoding UTF8
        $target = Join-Path $scratch 'target'
        $previousCargoHome = $env:CARGO_HOME
        $env:CARGO_HOME = Join-Path $scratch 'cargo-home'
        try {
            & cargo +1.75.0 build --offline --release --manifest-path $manifestPath --target-dir $target
            if ($LASTEXITCODE -ne 0) { throw 'Public login fixture did not compile offline' }
        } finally {
            $env:CARGO_HOME = $previousCargoHome
        }
        $exe = Join-Path $target 'release\test_public_login_ui.exe'
    }

    & $exe @testArgs
    if ($LASTEXITCODE -ne 0) { throw 'Public login fixture failed' }
} finally {
    Pop-Location
    $resolvedScratch = (Resolve-Path -LiteralPath $scratch).Path
    if ($resolvedScratch -ne $scratch -or (Get-Item -LiteralPath $resolvedScratch).Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
        throw 'Public login fixture cleanup requires a local scratch directory'
    }
    Remove-Item -LiteralPath $resolvedScratch -Recurse -Force
}
