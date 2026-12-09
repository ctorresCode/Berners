# Compila Berners y deja el navegador listo en la carpeta "dist\Berners".
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

$mingw = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages" -Directory -Filter 'BrechtSanders.WinLibs*' -ErrorAction SilentlyContinue |
    ForEach-Object { Join-Path $_.FullName 'mingw64\bin' } | Select-Object -First 1
$env:Path = "$env:USERPROFILE\.cargo\bin;$mingw;$env:Path"

# cargo escribe su progreso por stderr: con 'Stop' PowerShell lo tomaria como un error.
$ErrorActionPreference = 'Continue'
cargo build --release
if ($LASTEXITCODE -ne 0) { throw 'Error al compilar' }
$ErrorActionPreference = 'Stop'

$dll = Get-ChildItem 'target\release\build' -Recurse -Filter 'WebView2Loader.dll' |
    Where-Object { $_.Directory.Name -eq 'x64' } | Select-Object -First 1

$dist = 'dist\Berners'
New-Item -ItemType Directory -Force $dist | Out-Null
# Si Berners esta abierto, Windows no deja sobrescribirlo pero si renombrarlo:
# se aparta la version vieja y la nueva se usa la proxima vez que lo abras.
Remove-Item "$dist\*.viejo" -Force -ErrorAction SilentlyContinue
$abierto = [bool](Get-Process berners -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "*\dist\Berners\*" })
if ($abierto) {
    $marca = Get-Date -Format 'yyyyMMddHHmmss'
    Rename-Item "$dist\berners.exe" "berners.$marca.viejo" -ErrorAction SilentlyContinue
}
Copy-Item 'target\release\berners.exe' $dist -Force
if (-not (Test-Path "$dist\WebView2Loader.dll")) { Copy-Item $dll.FullName $dist -Force }

# Zip para subir a GitHub Releases (la pagina de descarga apunta a este nombre).
$zip = 'dist\Berners-windows.zip'
Compress-Archive -Path "$dist\berners.exe", "$dist\WebView2Loader.dll" -DestinationPath $zip -Force

Write-Host "Listo: $((Resolve-Path $dist).Path)\berners.exe"
Write-Host "Para descargar: $((Resolve-Path $zip).Path)"
if ($abierto) { Write-Host 'Berners estaba abierto: cierralo y vuelve a abrirlo para usar la version nueva.' }
