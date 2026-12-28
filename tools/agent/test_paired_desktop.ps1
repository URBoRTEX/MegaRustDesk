param(
    [Parameter(Mandatory)][string]$BuildRoot,
    [switch]$CheckRegistered,
    [switch]$OpenRegistered
)
$ErrorActionPreference='Stop'
$root=(Resolve-Path -LiteralPath $BuildRoot).Path
$base=Join-Path $root '.agent-build'
if ((Get-Item -LiteralPath $base -Force).Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
    throw 'Test directory must not be a link'
}
$deps=Join-Path $root 'target\release\deps'
$fp=Join-Path $root 'target\release\.fingerprint'
$meta=Get-ChildItem -LiteralPath $fp -Directory -Filter 'rustdesk-*' |
    ForEach-Object {Get-ChildItem -LiteralPath $_.FullName -File -Filter 'lib-librustdesk.json'} |
    Sort-Object LastWriteTime -Descending | Select-Object -First 1
if(-not $meta){throw 'Build Windows agent dependencies first'}
$info=Get-Content -LiteralPath $meta.FullName -Raw
$externs=@()
foreach ($crate in 'sha2','winapi','winreg') {
    $match=[regex]::Match($info,('"'+$crate+'",false,(\d+)'))
    if(-not $match.Success){throw "Missing release dependency $crate"}
    $bytes=[BitConverter]::GetBytes([uint64]::Parse($match.Groups[1].Value))
    $hash=[BitConverter]::ToString($bytes).Replace('-','').ToLowerInvariant()
    $dir=Get-ChildItem -LiteralPath $fp -Directory -Filter "$crate-*" | Where-Object {
        $marker=Join-Path $_.FullName "lib-$crate"
        (Test-Path -LiteralPath $marker -PathType Leaf) -and (Get-Content -LiteralPath $marker -Raw).Trim() -eq $hash
    }|Select-Object -First 1
    if(-not $dir){throw "Missing compiled dependency $crate"}
    $file=Join-Path $deps ('lib'+$dir.Name+'.rlib')
    if(-not (Test-Path -LiteralPath $file -PathType Leaf)){throw "Missing $crate library"}
    $externs+=@('--extern',"$crate=$file")
}
$dir=Join-Path $base ('paired-'+[guid]::NewGuid())
$fixture=Join-Path $dir 'fixture'
$exe=Join-Path $dir 'paired.exe'
$source=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..\src\agent\paired_desktop.rs')).Path
if([IO.Path]::GetDirectoryName($dir) -ne $base -or (Test-Path -LiteralPath $dir)){throw 'Invalid scratch directory'}
$null=New-Item -ItemType Directory -Path $dir
$null=New-Item -ItemType Directory -Path $fixture
try {
    & rustc +1.75.0 --edition 2021 --cfg paired_desktop_standalone -C panic=abort -C opt-level=1 -C debuginfo=0 $source -L "dependency=$deps" @externs -o $exe
    if($LASTEXITCODE){throw 'Paired desktop test compilation failed'}
    & $exe $fixture
    if($LASTEXITCODE){throw 'Paired desktop checks failed'}
    if($CheckRegistered -or $OpenRegistered){
        & $exe --check-registered
        if($LASTEXITCODE){throw 'Local adapter registration is not ready'}
    }
    if($OpenRegistered){
        & $exe --open-registered
        if($LASTEXITCODE){throw 'Windows did not accept the registered desktop adapter'}
    }
} finally {
    # Only the exact scratch files created for this invocation; never follow links.
    if((Resolve-Path -LiteralPath $dir).Path -ne $dir -or
       (Get-Item -LiteralPath $dir -Force).Attributes.HasFlag([IO.FileAttributes]::ReparsePoint) -or
       (Get-Item -LiteralPath $fixture -Force).Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)){throw 'Changed scratch directory'}
    foreach($p in @($exe,(Join-Path $dir 'paired.pdb'),(Join-Path $fixture 'PairedDesktop.exe'),(Join-Path $fixture 'foreign.dll'),(Join-Path $dir 'link-test.exe'))){
        if(Test-Path -LiteralPath $p -PathType Leaf){
            $item=Get-Item -LiteralPath $p -Force
            if($item.FullName -ne $p -or $item.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)){throw 'Changed test file'}
            Remove-Item -LiteralPath $p
        }
    }
    [IO.Directory]::Delete($fixture,$false)
    [IO.Directory]::Delete($dir,$false)
}
