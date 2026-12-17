# SPDX-License-Identifier: MPL-2.0
#Requires -Version 7.2
param(
    [Parameter(Mandatory)][string]$Destination,
    [string]$JavaHome = "$PSScriptRoot/../target/sign-tools/jdk-17.0.21.1+2-jre"
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'Run as the Windows user who signs Moon.' }
$folder = (Resolve-Path -LiteralPath $Destination).Path
$backup = Join-Path $folder 'moon-release-backup.p12'
if (Test-Path -LiteralPath $backup) { throw 'Backup already exists. Choose another empty folder.' }
$identity = Join-Path $env:LOCALAPPDATA 'Moon/Signing'
$keytool = Join-Path $JavaHome 'bin/keytool.exe'
$original = Get-Content "$identity/pass.dpapi" -Raw | ConvertTo-SecureString
$first = Read-Host 'New backup password (at least 20 characters)' -AsSecureString
$second = Read-Host 'Repeat password' -AsSecureString
try {
    $env:MOON_EXPORT_PASS = [System.Net.NetworkCredential]::new('', $first).Password
    if ($first.Length -lt 20 -or $env:MOON_EXPORT_PASS -cne [System.Net.NetworkCredential]::new('', $second).Password) {
        throw 'Passwords must match and contain at least 20 characters'
    }
    $env:MOON_SOURCE_PASS = [System.Net.NetworkCredential]::new('', $original).Password
    & $keytool -importkeystore -noprompt -srckeystore "$identity/moon-release.p12" -srcalias moon-release -srcstoretype PKCS12 -srcstorepass:env MOON_SOURCE_PASS -destkeystore $backup -deststoretype PKCS12 -deststorepass:env MOON_EXPORT_PASS -destkeypass:env MOON_EXPORT_PASS
    if ($LASTEXITCODE) { throw 'Backup failed' }
    & $keytool -list -keystore $backup -alias moon-release -storepass:env MOON_EXPORT_PASS
    if ($LASTEXITCODE) { throw 'Check backup before using it' }
} finally {
    Remove-Item Env:MOON_SOURCE_PASS,Env:MOON_EXPORT_PASS -ErrorAction SilentlyContinue
    $original.Dispose()
    $first.Dispose()
    $second.Dispose()
}
