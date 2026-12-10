# Downloads tastemaker.exe from the Releases page of this repository, and checks that it arrived intact.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$root = Split-Path $PSScriptRoot
$plugin = Get-Content (Join-Path $root 'plugin.json') -Raw | ConvertFrom-Json
$from = "$($plugin.repository.TrimEnd('/'))/releases/download/v$($plugin.version)"
$bin = Join-Path $root 'bin'
$new = Join-Path $bin 'download.tmp'
New-Item -ItemType Directory -Force $bin | Out-Null
Write-Host "Fetching $from/tastemaker.exe"
Invoke-WebRequest "$from/tastemaker.exe" -OutFile $new -UseBasicParsing
Invoke-WebRequest "$from/tastemaker.exe.sha256" -OutFile "$new.sha256" -UseBasicParsing
$want = ((Get-Content "$new.sha256" -Raw).Trim() -split '\s+')[0]
$got = (Get-FileHash $new -Algorithm SHA256).Hash
Remove-Item "$new.sha256"
if ($got -ne $want) { Remove-Item $new; throw 'The download does not match its checksum, so it was thrown away.' }
Move-Item $new (Join-Path $bin 'tastemaker.exe') -Force
Set-Content (Join-Path $bin "$($plugin.version).txt") 'This version is installed.'
