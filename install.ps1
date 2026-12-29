# Installs Tideline for the current user (no admin rights) and starts it.
#   .\install.ps1              install or update from .\tideline.exe
#   .\install.ps1 -Uninstall   remove the program; usage history is kept
param([switch]$Uninstall)
$ErrorActionPreference = 'Stop'

$dir  = Join-Path $env:LOCALAPPDATA 'Programs\Tideline'
$exe  = Join-Path $dir 'tideline.exe'
$link = Join-Path ([Environment]::GetFolderPath('Programs')) 'Tideline.lnk'
$run  = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'

# Stop only the installed copy
Get-Process tideline -ErrorAction SilentlyContinue | Where-Object Path -eq $exe | ForEach-Object {
    Stop-Process -Id $_.Id -Force
    $_.WaitForExit(5000) | Out-Null
}

if ($Uninstall) {
    Remove-ItemProperty $run -Name Tideline -ErrorAction SilentlyContinue
    Remove-Item $link, $exe -Force -ErrorAction SilentlyContinue
    Write-Host "Tideline removed. Your usage history is still in $env:LOCALAPPDATA\Tideline"
    return
}

New-Item -ItemType Directory -Force $dir | Out-Null
Copy-Item (Join-Path $PSScriptRoot 'tideline.exe') $exe -Force
$s = (New-Object -ComObject WScript.Shell).CreateShortcut($link)
$s.TargetPath = $exe
$s.Save()
Start-Process $exe
Write-Host "Tideline installed in $dir and started."
