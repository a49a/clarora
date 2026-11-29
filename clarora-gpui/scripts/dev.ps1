# Launch the local GPUI desktop client without requiring Node/npm.
& (Join-Path $PSScriptRoot 'setup-windows-dev.ps1') -Launch -AppArgs $args
exit $LASTEXITCODE
