# SPDX-License-Identifier: MPL-2.0
#Requires -Version 7.2
param(
    [Parameter(Mandatory)][string]$Apk,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{64}$')][string]$ExpectedSha256,
    [Parameter(Mandatory)][int]$PreviousCode,
    [string]$BuildTools = "$PSScriptRoot/../target/sign-tools/android-15",
    [string]$JavaHome = "$PSScriptRoot/../target/sign-tools/jdk-17.0.21.1+2-jre"
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'This signer uses Windows DPAPI.' }
$identity = Join-Path $env:LOCALAPPDATA 'Moon/Signing'
$pin = '9a764c78456c3b6d7863f8b2fa3026227d18d6d6d951622dbe47453e23e85a59'
$version = (Get-Content "$PSScriptRoot/../src-tauri/tauri.conf.json" -Raw | ConvertFrom-Json).version
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw 'Invalid version' }
$java = "$JavaHome/bin/java.exe"
$signer = "$BuildTools/lib/apksigner.jar"
$dest = (New-Item -ItemType Directory -Force "$PSScriptRoot/../target/releases").FullName
$out = Join-Path $dest "Moon-$version-arm64.apk"
if (Test-Path -LiteralPath $out) { throw "Already exists: $out" }
$tmp = Join-Path $dest ([guid]::NewGuid().ToString())
$null = New-Item -ItemType Directory -Path $tmp
try {
    Copy-Item -LiteralPath $Apk -Destination "$tmp/input.apk"
    if ((Get-FileHash "$tmp/input.apk").Hash -ne $ExpectedSha256) { throw 'Build hash mismatch' }
    # Native Android tools on Windows may reject an absolute path containing Cyrillic.
    Push-Location -LiteralPath $tmp
    try {
        $info = & "$BuildTools/aapt.exe" dump badging input.apk
    } finally { Pop-Location }
    if ($LASTEXITCODE -or ($info -match '^application-debuggable') -or !($info -match "^native-code:.*'arm64-v8a'")) {
        throw 'Release ARM64 APK required'
    }
    if ($info[0] -notmatch "^package: name='app\.moonchat\.mobile' versionCode='(\d+)' versionName='([^']+)'") {
        throw 'Unexpected Android package'
    }
    $code = [int]$Matches[1]
    if ($code -le $PreviousCode -or $Matches[2] -ne $version) { throw 'Unexpected version or downgrade' }
    Push-Location -LiteralPath $tmp
    try {
        & "$BuildTools/zipalign.exe" -c -P 16 4 input.apk
    } finally { Pop-Location }
    if ($LASTEXITCODE) { throw 'Invalid APK alignment' }
    $secret = Get-Content "$identity/pass.dpapi" -Raw | ConvertTo-SecureString
    try {
        $env:MOON_SIGN_PASS = [System.Net.NetworkCredential]::new('', $secret).Password
        & $java -jar $signer sign --ks "$identity/moon-release.p12" --ks-key-alias moon-release --ks-pass env:MOON_SIGN_PASS --v4-signing-enabled false --out "$tmp/signed.apk" "$tmp/input.apk"
        if ($LASTEXITCODE) { throw 'Signing failed' }
    } finally {
        Remove-Item Env:MOON_SIGN_PASS -ErrorAction SilentlyContinue
        $secret.Dispose()
    }
    $report = & $java -jar $signer verify --verbose --print-certs "$tmp/signed.apk"
    $certs = @($report -match 'certificate SHA-256 digest:')
    if ($LASTEXITCODE -or !$certs.Count -or ($certs -notmatch ": $pin$") -or !($report -match '^Verified using v2 .*true$')) {
        throw 'Unexpected signer or invalid APK signature'
    }
    Move-Item -LiteralPath "$tmp/signed.apk" -Destination $out
    $hash = (Get-FileHash $out).Hash.ToLowerInvariant()
    "$hash  $(Split-Path $out -Leaf)" | Set-Content "$out.sha256" -Encoding ascii
    [pscustomobject]@{ APK=$out; VersionCode=$code; SHA256=$hash; Certificate=$pin }
} finally {
    foreach ($name in 'input.apk','signed.apk') {
        $file = Join-Path $tmp $name
        if (Test-Path -LiteralPath $file) { Remove-Item -LiteralPath $file }
    }
    [System.IO.Directory]::Delete($tmp)
}
