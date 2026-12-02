function Assert-WebView2InstallerSignature([string]$Path) {
    $signature = Get-AuthenticodeSignature -LiteralPath $Path
    if ($signature.Status -ne 'Valid' -or $null -eq $signature.SignerCertificate -or
        $signature.SignerCertificate.GetNameInfo(
            [Security.Cryptography.X509Certificates.X509NameType]::SimpleName, $false
        ) -cne 'Microsoft Corporation') {
        throw 'The WebView2 installer must have a valid Microsoft Corporation signature.'
    }
}
