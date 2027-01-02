# Installs or updates the program for servers and terminals, see install.ps1.
$page = if ($env:REMOTARIUM_PAGE) { $env:REMOTARIUM_PAGE } else { 'https://habitual69.github.io/remotarium' }
& ([scriptblock]::Create((Invoke-RestMethod "$page/install.ps1" -UseBasicParsing))) -Cli
