# Installs the latest Remotarium on Windows, for your account only. Run it again to update.
#   irm https://habitual69.github.io/remotarium/install.ps1 | iex
# Only the program for servers and terminals, without a window:
#   irm https://habitual69.github.io/remotarium/cli.ps1 | iex
param([switch]$Cli)
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue' # It makes downloads very slow in Windows PowerShell.
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor 3072 # TLS 1.2
    $page = 'https://habitual69.github.io/remotarium'
    if ($env:REMOTARIUM_PAGE) { $page = $env:REMOTARIUM_PAGE }

    $folder = Join-Path $env:LOCALAPPDATA 'Programs\remotarium-cli'
    $program = Join-Path $folder 'remotarium-cli.exe'
    if ($Cli) {
        # A service runs a copy of its own, so that one may go on.
        if (Get-Process remotarium-cli -ErrorAction SilentlyContinue | Where-Object Path -eq $program) {
            Write-Warning 'remotarium-cli is running. End it with Ctrl+C in its window, then run this again.'
            return
        }
    }
    # The installer would close it, and whatever it is transferring.
    elseif (Get-Process remotarium -ErrorAction SilentlyContinue) {
        Write-Warning 'Remotarium is open. Quit it, also near the clock, then run this again.'
        return
    }
    $end = if ($Cli) { 'remotarium-cli-*-windows-x64.zip' } else { '*-windows-x64-setup.exe' }
    $release = Invoke-RestMethod "$page/release.json" -UseBasicParsing
    $name = $release.assets.name | Where-Object { $_ -like $end } | Select-Object -First 1
    if (!$name) { throw "The latest version has no such file for Windows: $page" }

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
        $version = $release.tag_name.TrimStart('v')
        if ($Cli) {
            Expand-Archive -LiteralPath $file -DestinationPath $dir
            New-Item -ItemType Directory $folder -Force | Out-Null
            Copy-Item "$dir\remotarium-cli\*" $folder -Force
            Write-Host "remotarium-cli $version is installed. To run it in this terminal:"
            Write-Host "  & '$program' run"
            Write-Host 'To run it as a service, in a PowerShell that runs as administrator:'
            Write-Host "  & '$program' service install"
            return
        }
        $setup = Start-Process $file /S -Wait -PassThru
        if ($setup.ExitCode) { throw "The installer ended with error $($setup.ExitCode)." }
        Write-Host "Remotarium $version is installed. Open it from the Start menu."
    }
    finally { Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue }
}
