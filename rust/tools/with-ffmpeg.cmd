@echo off
rem ASCII only: cmd reads batch files in the OEM code page. See rust/.cargo/config.toml.
rem cmd cannot read a variable longer than 8191 characters (it expands to nothing, even with
rem delayed expansion), and cargo can make PATH longer than that: whisper-rs-sys reports every
rem folder of its CMake build as a link search path, and cargo adds them all to PATH when it runs
rem a test. So PowerShell, which reads PATH from the process itself, adds the FFmpeg folder.
rem cmd cannot search such a PATH either, so PowerShell is called by its full path.
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "%~dp0with-ffmpeg.ps1" %*
exit /b %errorlevel%
