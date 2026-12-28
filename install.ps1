$ErrorActionPreference = "Stop"

# Ensure TLS 1.2 on older Windows 10 PowerShell 5.1
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$Repo = "akbarfitron/dot-os"
$ApiUrl = "https://api.github.com/repos/$Repo/releases/latest"

Write-Host ""
Write-Host "  DOTS.OS Installer" -ForegroundColor White
Write-Host "  Fetching latest release from github.com/$Repo ..." -ForegroundColor DarkGray

$headers = @{
    "User-Agent" = "dot-os-installer"
    "Accept"     = "application/vnd.github+json"
}

$release = Invoke-RestMethod -Uri $ApiUrl -Headers $headers -TimeoutSec 15
$tag = $release.tag_name
$asset = $release.assets | Where-Object { $_.name -like "*.exe" } | Select-Object -First 1

if (-not $asset) {
    throw "No installer (.exe) found in release $tag."
}

$tempExe = Join-Path $env:TEMP $asset.name
Write-Host "  Downloading $($asset.name) ($tag) ..." -ForegroundColor Cyan
Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $tempExe -UseBasicParsing -TimeoutSec 120

$running = Get-Process -Name "nothing-os" -ErrorAction SilentlyContinue
if ($running) {
    Write-Host "  Stopping running nothing-os.exe for upgrade ..." -ForegroundColor DarkGray
    $running | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 600
}

Write-Host "  Installing silently ..." -ForegroundColor Cyan
$proc = Start-Process -FilePath $tempExe -ArgumentList "--silent" -Wait -PassThru
Remove-Item -Path $tempExe -Force -ErrorAction SilentlyContinue

if ($proc.ExitCode -ne 0) {
    throw "Installer exited with code $($proc.ExitCode). Check $env:LOCALAPPDATA\NothingDesktopOS\setup-error.log"
}

$appExe = Join-Path $env:LOCALAPPDATA "Programs\NothingDesktopOS\nothing-os.exe"
if (-not (Test-Path $appExe)) {
    throw "Installation finished, but $appExe was not found."
}

Start-Process -FilePath $appExe -WorkingDirectory (Split-Path $appExe)
Write-Host "  Installed DOTS.OS $tag successfully!" -ForegroundColor Green
Write-Host "  Path : $appExe" -ForegroundColor DarkGray
Write-Host "  Quit : Ctrl+Alt+Q  |  Spotlight : Alt+Space" -ForegroundColor DarkGray
Write-Host ""
