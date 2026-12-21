param([Parameter(Mandatory)][string]$Binary)
$ErrorActionPreference = 'Stop'
if (!$env:WINDOWS_CERT_PFX_BASE64 -and !$env:WINDOWS_CERT_PASSWORD) {
    Write-Output '::notice::Windows signing is not configured. Distribution relies on signed checksums.'
    return
}
if (!$env:WINDOWS_CERT_PFX_BASE64 -or !$env:WINDOWS_CERT_PASSWORD) {
    throw 'Windows signing configuration is incomplete.'
}
$certificate = [System.Security.Cryptography.X509Certificates.X509Certificate2]::new(
    [Convert]::FromBase64String($env:WINDOWS_CERT_PFX_BASE64),
    $env:WINDOWS_CERT_PASSWORD
)
try {
    if (!$certificate.HasPrivateKey) { throw 'Signing certificate has no private key.' }
    $signature = Set-AuthenticodeSignature -FilePath $Binary -Certificate $certificate -HashAlgorithm SHA256 -TimestampServer 'http://timestamp.digicert.com'
    $verified = Get-AuthenticodeSignature -LiteralPath $Binary
    if ($signature.Status -ne 'Valid' -or $verified.Status -ne 'Valid' -or !$verified.TimeStamperCertificate -or $verified.SignerCertificate.Thumbprint -ne $certificate.Thumbprint) {
        throw 'Authenticode signature or timestamp validation failed.'
    }
} finally {
    $certificate.Dispose()
}
