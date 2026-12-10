# Vulkan 版（whisper-rs の feature "vulkan"）を cargo で作る・試すときに使う。引数はそのまま cargo に渡す。
#   例: pwsh rust/tools/cargo-vulkan.ps1 test -p snipsync-whisper --features vulkan
# 理由は PITFALLS.md（2026-12-11 の Vulkan のパス長）。ggml の vulkan-shaders-gen は入れ子の CMake で、
# MSBuild の FileTracker が 260 文字を超えるパスに書けずに落ちる。中間生成物を短い置き場に移して避ける。
$ErrorActionPreference = 'Stop'
if (-not $env:VULKAN_SDK) {
    $env:VULKAN_SDK = [Environment]::GetEnvironmentVariable('VULKAN_SDK', 'Machine')
}
if (-not $env:VULKAN_SDK) { throw 'VULKAN_SDK が無い。Vulkan SDK（winget の KhronosGroup.VulkanSDK）を入れる' }
# ハッシュつき（{workspace-path-hash}）では、まだ 260 文字を超える。
$env:CARGO_BUILD_BUILD_DIR = '{cargo-cache-home}/b'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    & cargo @args
    exit $LASTEXITCODE
} finally {
    Pop-Location
}
