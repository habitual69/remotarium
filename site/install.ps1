# Installs the latest Remotarium on Windows, for your account only. Run it again to update.
#   irm https://habitual69.github.io/remotarium/install.ps1 | iex
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue' # It makes downloads very slow in Windows PowerShell.
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor 3072 # TLS 1.2
    $page = 'https://habitual69.github.io/remotarium'
    if ($env:REMOTARIUM_PAGE) { $page = $env:REMOTARIUM_PAGE }

    # The installer would close it, and whatever it is transferring.
    if (Get-Process remotarium -ErrorAction SilentlyContinue) {
        Write-Warning 'Remotarium is open. Quit it, also near the clock, then run this again.'
        return
    }
    $release = Invoke-RestMethod "$page/release.json" -UseBasicParsing
    $name = $release.assets.name | Where-Object { $_ -like '*-windows-x64-setup.exe' } | Select-Object -First 1
    if (!$name) { throw "The latest version has no installer for Windows: $page" }

    $dir = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid())
    New-Item -ItemType Directory $dir | Out-Null
    try {
        Write-Host "Downloading $name"
        $file = Join-Path $dir $name
        Invoke-WebRequest "$page/files/$name" -OutFile $file -UseBasicParsing
        Invoke-WebRequest "$page/files/SHA256SUMS" -OutFile "$dir\sums" -UseBasicParsing
        $sum = (Get-FileHash $file -Algorithm SHA256).Hash
        # Sums made on Windows have a star before the name.
        if (!(Select-String -LiteralPath "$dir\sums" -Pattern "^$sum [ *]$([regex]::Escape($name))$" -Quiet)) {
            throw 'The download is damaged, so nothing was installed. Run this again.'
        }
        $setup = Start-Process $file /S -Wait -PassThru
        if ($setup.ExitCode) { throw "The installer ended with error $($setup.ExitCode)." }
        Write-Host "Remotarium $($release.tag_name.TrimStart('v')) is installed. Open it from the Start menu."
    }
    finally { Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue }
}
