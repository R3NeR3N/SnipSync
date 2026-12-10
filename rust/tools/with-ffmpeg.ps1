# ASCII only: Windows PowerShell 5.1 reads a file without a BOM in the ANSI code page.
# Runs the program in the arguments with the FFmpeg DLL folder at the head of PATH (see with-ffmpeg.cmd).
$env:Path = (Join-Path $PSScriptRoot '..\.tools\ffmpeg\bin') + ';' + $env:Path
$program = $args[0]
$rest = @($args | Select-Object -Skip 1)
& $program @rest
exit $LASTEXITCODE
