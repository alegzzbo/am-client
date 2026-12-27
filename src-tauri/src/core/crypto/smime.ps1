# Fixed Windows PowerShell worker. Data arrives over stdin, never as script arguments.
using namespace System.Security.Cryptography
using namespace System.Security.Cryptography.Pkcs
using namespace System.Security.Cryptography.X509Certificates
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Add-Type -AssemblyName System.Security
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$utf8 = [Text.Encoding]::UTF8
$request = $utf8.GetString([Convert]::FromBase64String([Console]::In.ReadToEnd())) | ConvertFrom-Json
function Read-Identities {
    foreach ($storeName in 'My','AddressBook') {
        $store = [X509Store]::new($storeName,[StoreLocation]::CurrentUser)
        try {
            $store.Open([OpenFlags]::ReadOnly)
            foreach ($cert in $store.Certificates) { $cert }
        } finally { $store.Close() }
    }
}
function Get-MailAddress($cert) {
    $cert.GetNameInfo([X509NameType]::EmailName,$false)
}
function Test-MailCertificate($cert, $usage, $extra) {
    $chain = [X509Chain]::new()
    try {
        $policy = $chain.ChainPolicy
        $policy.RevocationMode = [X509RevocationMode]::Online
        $policy.RevocationFlag = [X509RevocationFlag]::ExcludeRoot
        $policy.UrlRetrievalTimeout = [TimeSpan]::FromSeconds(10)
        [void]$policy.ApplicationPolicy.Add([Oid]::new('1.3.6.1.5.5.7.3.4'))
        if ($extra) { $policy.ExtraStore.AddRange([X509Certificate2Collection]$extra) }
        foreach ($ext in $cert.Extensions) {
            if ($ext -is [X509BasicConstraintsExtension] -and $ext.CertificateAuthority) { return $false }
            if ($ext -is [X509KeyUsageExtension] -and !($ext.KeyUsages -band $usage)) { return $false }
        }
        return $chain.Build($cert)
    } finally { $chain.Dispose() }
}
$signUsage = [X509KeyUsageFlags]::DigitalSignature -bor [X509KeyUsageFlags]::NonRepudiation
$encUsage = [X509KeyUsageFlags]::KeyEncipherment -bor [X509KeyUsageFlags]::KeyAgreement
function Find-Identity($address, $sign) {
    $selected = if ($sign) { $request.key } else { $request.certs.$address }
    $candidates = @($identities | Where-Object {
        (Get-MailAddress $_) -eq $address -and (!$sign -or $_.HasPrivateKey) -and (!$selected -or $_.Thumbprint -eq $selected) -and
        ($address -ne $request.sender -or $_.HasPrivateKey)
    } | Sort-Object NotAfter -Descending)
    $usage = if ($sign) { $signUsage } else { $encUsage }
    foreach ($c in $candidates) {
        if (Test-MailCertificate $c $usage $null) { return $c }
    }
    $script:problem = "Нет подходящего доверенного сертификата S/MIME для $address. Проверьте адрес, назначение, срок, цепочку и отзыв сертификата."
    throw 'certificate unavailable'
}
$problem = 'Ошибка S/MIME. Проверьте сертификаты и доступ к закрытому ключу.'
$result = @{}
try {
    $data = [Convert]::FromBase64String($request.data)
    if ($request.op -in 'list','sign','encrypt') { $identities = @(Read-Identities) }
    switch ($request.op) {
        'import' {
            $problem = 'Не удалось импортировать сертификат. Проверьте формат, пароль и адрес электронной почты.'
            $kind = [X509Certificate2]::GetCertContentType($data)
            if ($kind -eq [X509ContentType]::Pfx) {
                $flags = [X509KeyStorageFlags]::UserKeySet -bor [X509KeyStorageFlags]::PersistKeySet
                $cert = [X509Certificate2]::new($data, [string]$request.password, $flags)
                if (!$cert.HasPrivateKey) { throw 'no private key' }
                $name = 'My'
            } elseif ($kind -eq [X509ContentType]::Cert) {
                $cert = [X509Certificate2]::new($data)
                $name = 'AddressBook'
            } else { throw 'unsupported format' }
            if (!(Get-MailAddress $cert)) { throw 'no email' }
            $store = [X509Store]::new($name,[StoreLocation]::CurrentUser)
            try {
                $store.Open([OpenFlags]::ReadWrite)
                $store.Add($cert)
            } finally { $store.Close(); $cert.Dispose() }
        }
        'list' {
            $result['keys'] = @(foreach ($c in $identities) {
                $addr = Get-MailAddress $c
                if ($addr) {
                    @{thumbprint=$c.Thumbprint; email=$addr; has_private_key=$c.HasPrivateKey; display_name=$c.GetNameInfo([X509NameType]::SimpleName,$false); expiry=$c.NotAfter.ToString('yyyy-MM-dd')}
                }
            })
        }
        'sign' {
            $cert = Find-Identity $request.sender $true
            $cms = [SignedCms]::new([ContentInfo]::new($data), $true)
            $signer = [CmsSigner]::new($cert)
            $signer.DigestAlgorithm = [Oid]::new('2.16.840.1.101.3.4.2.1')
            $signer.IncludeOption = [X509IncludeOption]::ExcludeRoot
            $cms.ComputeSignature($signer)
            $result.data = [Convert]::ToBase64String($cms.Encode())
        }
        'encrypt' {
            $recipients = [CmsRecipientCollection]::new()
            foreach ($address in $request.recipients) {
                $cert = Find-Identity $address $false
                [void]$recipients.Add([CmsRecipient]::new($cert))
            }
            $algorithm = [AlgorithmIdentifier]::new([Oid]::new('2.16.840.1.101.3.4.1.42'))
            $cms = [EnvelopedCms]::new([ContentInfo]::new($data), $algorithm)
            $cms.Encrypt($recipients)
            $result.data = [Convert]::ToBase64String($cms.Encode())
        }
        { $_ -in 'open','verify' } {
            if ($request.op -eq 'open') {
                $type = [ContentInfo]::GetContentType($data).Value
                if ($type -eq '1.2.840.113549.1.7.3') {
                    if (!$request.allow_decrypt) { throw 'unexpected encrypted data' }
                    $problem = 'Не удалось расшифровать S/MIME. Нужен личный сертификат с соответствующим закрытым ключом.'
                    $cms = [EnvelopedCms]::new()
                    $cms.Decode($data)
                    $cms.Decrypt()
                    $result.encrypted = $true
                    $result.data = [Convert]::ToBase64String($cms.ContentInfo.Content)
                    break
                }
                if ($type -ne '1.2.840.113549.1.7.2') { throw 'unsupported CMS type' }
                $cms = [SignedCms]::new()
                $cms.Decode($data)
                $result.data = [Convert]::ToBase64String($cms.ContentInfo.Content)
            } else {
                $cms = [SignedCms]::new([ContentInfo]::new($data),$true)
                $cms.Decode([Convert]::FromBase64String($request.signature))
                if (!$cms.Detached) { throw 'not detached' }
            }
            $result.state = 'unverified'
            if (!$request.sender) { break }
            if ($cms.SignerInfos.Count -ne 1) { break }
            $signer = $cms.SignerInfos[0]
            $cert = $signer.Certificate
            if (!$cert) { break }
            $result.key = $cert.Thumbprint
            if ($signer.DigestAlgorithm.Value -notin '2.16.840.1.101.3.4.2.1','2.16.840.1.101.3.4.2.2','2.16.840.1.101.3.4.2.3') { break }
            try { $cms.CheckSignature($true) }
            catch { $result.state = 'invalid'; break }
            if ($request.sender -and (Get-MailAddress $cert) -ne $request.sender) {
                $result.state = 'invalid'
            } elseif ($request.sender -and (Test-MailCertificate $cert $signUsage $cms.Certificates)) {
                $result.state = 'valid'
            }
        }
        default { throw 'unsupported operation' }
    }
} catch {
    $result = @{error=$problem}
}
[Console]::Write(($result | ConvertTo-Json -Compress -Depth 4))
