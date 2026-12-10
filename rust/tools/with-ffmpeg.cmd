@echo off
rem ASCII only: cmd reads batch files in the OEM code page. See rust/.cargo/config.toml.
set "PATH=%~dp0..\.tools\ffmpeg\bin;%PATH%"
%*
exit /b %errorlevel%
