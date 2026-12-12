param([string]$MakeNSIS = "makensis")
$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    $project = 'src-tauri/Cargo.toml'
    & cargo test --release --locked --manifest-path $project
    if ($LASTEXITCODE) { throw 'Проверки Rust не прошли' }
    & cargo build --release --locked --manifest-path $project
    if ($LASTEXITCODE) { throw 'Не удалось собрать приложение' }
    $metadata = & cargo metadata --locked --no-deps --format-version 1 --manifest-path $project | ConvertFrom-Json
    $release = Join-Path $metadata.target_directory 'release'
    if ((& rustc -vV) -match 'host: .*windows-gnu') {
        if (!(Test-Path -LiteralPath (Join-Path $release 'WebView2Loader.dll'))) { throw 'Отсутствует WebView2Loader.dll' }
    }
    [void][IO.Directory]::CreateDirectory((Join-Path $PSScriptRoot 'dist'))
    & $MakeNSIS '/V2' '/INPUTCHARSET' 'UTF8' "/DBUILD_DIR=$release" 'setup/Installer.nsi'
    if ($LASTEXITCODE) { throw 'Не удалось собрать установщик' }
    $version = ($metadata.packages | Where-Object name -eq 'zapretgui').version
    Get-FileHash -LiteralPath "dist/zapretGUI-$version-setup-x64.exe"
} finally { Pop-Location }

