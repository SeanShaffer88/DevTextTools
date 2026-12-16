param(
    [Parameter(Mandatory = $true)]
    [ValidatePattern('^v\d+\.\d+\.\d+$')]
    [string]$Tag
)

$ErrorActionPreference = 'Stop'
$names = @(
    "DevTextTools-$Tag-x64-Setup.exe",
    "DevTextTools-$Tag-x64-Portable.zip",
    'SHA256SUMS.txt'
)
$temp = Join-Path ([System.IO.Path]::GetTempPath()) "DevTextTools-$Tag-release-check"
New-Item -ItemType Directory -Force -Path $temp | Out-Null
try {
    foreach ($name in $names) {
        gh release download $Tag --repo SeanShaffer88/DevTextTools --pattern $name --dir $temp
        if ($LASTEXITCODE -ne 0) { throw "Could not download $name from release $Tag" }
    }

    $expected = @{}
    foreach ($line in Get-Content (Join-Path $temp 'SHA256SUMS.txt')) {
        if ($line -match '^([0-9a-fA-F]{64})\s+\*?(.+)$') {
            $expected[$Matches[2].Trim()] = $Matches[1].ToLowerInvariant()
        } else {
            throw "Malformed checksum line: $line"
        }
    }
    foreach ($name in $names | Where-Object { $_ -ne 'SHA256SUMS.txt' }) {
        if (-not $expected.ContainsKey($name)) { throw "Checksum missing for $name" }
        $actual = (Get-FileHash (Join-Path $temp $name) -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($actual -ne $expected[$name]) { throw "SHA-256 mismatch for $name" }
        Write-Host "Verified $name ($actual)"
    }
    Write-Host "Release $Tag assets downloaded and checksum-verified. Smoke-test installer and portable startup on Windows before declaring it verified."
} finally {
    Remove-Item -LiteralPath $temp -Recurse -Force -ErrorAction SilentlyContinue
}
