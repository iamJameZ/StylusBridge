# Builds what a release has: the installer and the portable zip, in target\dist.
# Needs Rust, and Inno Setup 6 for the installer: winget install JRSoftware.InnoSetup
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
Push-Location $root
try {
    $version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version = "(.+?)"').Groups[1].Value

    # or the program would have the paths of whoever builds it in it
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
    $rustup = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { "$env:USERPROFILE\.rustup" }
    $env:CARGO_ENCODED_RUSTFLAGS = @("$cargoHome=cargo", "$rustup=rustup", "$root=.").ForEach({ "--remap-path-prefix=$_" }) -join [char]0x1f
    try { cargo build --release --locked --target-dir target\dist } finally { Remove-Item Env:CARGO_ENCODED_RUSTFLAGS }
    if ($LASTEXITCODE) { throw 'The build failed' }

    $files = 'target\dist\portable'
    if (Test-Path $files) { Remove-Item $files -Recurse }
    New-Item -ItemType Directory $files | Out-Null
    Copy-Item target\dist\release\excalidraw-rs.exe $files
    Copy-Item LICENSE "$files\LICENSE.txt"
    Copy-Item licenses $files -Recurse
    Compress-Archive "$files\*" "target\dist\excalidraw-rs-$version-portable.zip" -Force

    $inno = "$env:LOCALAPPDATA\Programs\Inno Setup 6", "${env:ProgramFiles(x86)}\Inno Setup 6", "$env:ProgramFiles\Inno Setup 6" |
        Where-Object { Test-Path "$_\ISCC.exe" } | Select-Object -First 1
    if (-not $inno) { throw 'Inno Setup 6 is missing: winget install JRSoftware.InnoSetup' }
    & "$inno\ISCC.exe" /Qp "/DVersion=$version" installer\setup.iss
    if ($LASTEXITCODE) { throw 'The installer failed' }
    Get-FileHash "target\dist\excalidraw-rs-$version-*" | Format-List Hash, Path
} finally { Pop-Location }
