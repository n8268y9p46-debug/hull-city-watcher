$ErrorActionPreference = "Stop"
$exePath = Join-Path $PSScriptRoot "target\release\hull-city-watcher.exe"
$cerPath = Join-Path $PSScriptRoot "certs\HullCityCN-CodeSign.cer"
New-Item -ItemType Directory -Force -Path (Split-Path $cerPath) | Out-Null

if (!(Test-Path $exePath)) {
    throw "未找到 $exePath，请先执行 cargo build --release"
}

$subject = "CN=Hull City CN (Hull City Watcher)"
$cert = Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert |
    Where-Object { $_.Subject -eq $subject -and $_.NotAfter -gt (Get-Date).AddDays(30) } |
    Sort-Object NotAfter -Descending |
    Select-Object -First 1

if (-not $cert) {
    $cert = New-SelfSignedCertificate `
        -Type CodeSigningCert `
        -Subject $subject `
        -FriendlyName "Hull City CN Code Signing" `
        -CertStoreLocation "Cert:\CurrentUser\My" `
        -KeyAlgorithm RSA `
        -KeyLength 2048 `
        -HashAlgorithm SHA256 `
        -NotAfter (Get-Date).AddYears(10)
}

Export-Certificate -Cert $cert -FilePath $cerPath -Force | Out-Null
$sig = Set-AuthenticodeSignature -FilePath $exePath -Certificate $cert -HashAlgorithm SHA256
Write-Host ("Signed: " + $exePath + " | Status=" + $sig.Status + " | Thumbprint=" + $cert.Thumbprint)
