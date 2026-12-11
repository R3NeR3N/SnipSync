# Rust 版の配布物を作る（Phase 5）: NSIS のインストーラーと、持ち運び版（フォルダーの zip）。文字起こしは Vulkan 版。
#   使い方: pwsh rust/tools/build-release.ps1 [-Python <python.exe>] [-SkipBuild]
#   -Python は scripts/fetch_auto_editor.py・third_party_licenses.py・native_licenses.py を動かすだけ（標準ライブラリのみ）。
#     手元はホストの .venv\Scripts\python.exe。
#   -SkipBuild は、作り済みの exe とインストーラーから、同梱物と zip だけを作り直す。
#   -UpdateTestServer は、自動更新の入れ替えを試すためのビルド（feature update-test-server。環境変数
#     SNIPSYNC_UPDATE_TEST_SERVER の手元のサーバー 127.0.0.1 から更新を取る）。出力は build/rust-release-test/。配らない。
#   製品版（-UpdateTestServer なし）は、exe に試験用の口（その環境変数の名前）が無いことを確かめてから置く。
#   インストーラーの名前は Tauri の既定の SnipSync_<版>_x64-setup.exe のまま（自動更新はこの名前の asset だけを選ぶ。
#   snipsync-updater の installer_name と tests/names.rs）。
# 前提: rust/.tools（scripts/fetch_rust_tools.py）、Vulkan SDK（環境変数 VULKAN_SDK）、tauri-cli 2.x（cargo tauri）、
#       rust/apps/desktop の node_modules（npm ci）。
# 出力（build/rust-release/。git の外）:
#   res/                            … exe の横に置く同梱物（FFmpeg の DLL・auto-editor.exe・licenses/）
#   SnipSync_<版>_x64-setup.exe     … NSIS のインストーラー（利用者ごとに入れる。管理者の権限は要らない）
#   SnipSync_<版>_x64-portable.zip  … 持ち運び版（展開して SnipSync.exe を開く）
#   SHA256SUMS.txt
#   cargo-messages.jsonl            … ビルドの記録（配らない。ネイティブのライブラリのライセンス一覧の元）
# 設定は src-tauri/tauri.release.conf.json（tauri.conf.json に重ねる。開発の起動には効かない）。
param(
    [string]$Python = 'python',
    [switch]$SkipBuild,
    [switch]$UpdateTestServer
)
$ErrorActionPreference = 'Stop'

$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$rust = Join-Path $repo 'rust'
$desktop = Join-Path $rust 'apps\desktop'
$out = Join-Path $repo $(if ($UpdateTestServer) { 'build\rust-release-test' } else { 'build\rust-release' })
$res = Join-Path $repo 'build\rust-release\res'  # tauri.release.conf.json の resources が指す置き場（試験用のビルドも同じ）
# feature vulkan: Vulkan 版の文字起こし。src-tauri/build.rs が vulkan-1.dll を遅延読み込みにする（下の 3 で確かめる）
$features = 'vulkan'
if ($UpdateTestServer) { $features += ',update-test-server' }
$lic = Join-Path $res 'licenses'
$ffmpeg = Join-Path $rust '.tools\ffmpeg'
$version = (Get-Content (Join-Path $desktop 'package.json') -Raw | ConvertFrom-Json).version

function Assert-Exit([string]$What) {
    if ($LASTEXITCODE) { throw "$What が失敗した（終了コード $LASTEXITCODE）" }
}

# ── 1. 同梱物（tauri.release.conf.json の resources が、res/ の中身をそのまま exe の横に置く）
if (Test-Path $res) { Remove-Item $res -Recurse -Force }
New-Item -ItemType Directory -Force $lic | Out-Null

# auto-editor: Python 版（build/app.spec）と同じく配布物に入れる。固定版を SHA-256 で照合して build/vendor/ に取る。
& $Python (Join-Path $repo 'scripts\fetch_auto_editor.py')
Assert-Exit 'auto-editor の取得'
$ae = Join-Path $repo 'build\vendor\auto-editor.exe'
$aeHash = (Get-FileHash $ae -Algorithm SHA256).Hash.ToLowerInvariant()
# Rust 版は exe の横の auto-editor を照合せずに使う（aebin.rs の bundled_path）。Rust 版の固定値とも合うかを、ここで確かめる。
$aebinRs = Get-Content (Join-Path $rust 'crates\snipsync-autoeditor\src\aebin.rs') -Raw
if (-not $aebinRs.Contains("`"$aeHash`"")) { throw "auto-editor の SHA-256（$aeHash）が aebin.rs の固定値に無い" }
Copy-Item $ae (Join-Path $res 'auto-editor.exe')

# FFmpeg の共有ライブラリ（LGPL）。動的リンクなので DLL のまま置き、ライセンス文と、対応するソースの在りかを添える。
# exe は 7 つの DLL すべてを起動時に読む（dumpbin /dependents で確認。ffmpeg.exe などの道具は置かない）。
$dlls = Get-ChildItem (Join-Path $ffmpeg 'bin') -Filter *.dll
if ($dlls.Count -ne 7) { throw "FFmpeg の DLL が 7 つでない（$($dlls.Count)）: $ffmpeg（scripts/fetch_rust_tools.py の版が変わった？）" }
$dlls | Copy-Item -Destination $res
$ffVersion = (Select-String -Path (Join-Path $ffmpeg 'include\libavutil\ffversion.h') -Pattern 'FFMPEG_VERSION "([^"]+)"').Matches[0].Groups[1].Value
$ffCommit = ($ffVersion -split '-g')[-1]
Copy-Item (Join-Path $ffmpeg 'LICENSE.txt') (Join-Path $lic 'FFmpeg-LICENSE.txt')
Copy-Item (Join-Path $repo 'LICENSE') (Join-Path $lic 'SnipSync-LICENSE.txt')
Copy-Item (Join-Path $repo 'src\snipsync\assets\fonts\OFL.txt') (Join-Path $lic 'BIZ-UD-Gothic-OFL.txt')
Copy-Item (Join-Path $rust 'crates\snipsync-core\models\budoux\LICENSE') (Join-Path $lic 'BudouX-LICENSE.txt')
# exe に入る Rust のクレートと、画面の npm の部品のライセンス一覧。依存が変わっても古くならないよう、毎回作り直す。
# 許容的でないライセンス（GPL・MPL など）や不明の部品が、確かめないまま増えていたら止まる（スクリプトの REVIEWED）。
& $Python (Join-Path $repo 'scripts\third_party_licenses.py') --out (Join-Path $lic 'THIRD-PARTY-RUST-NPM.txt')
Assert-Exit 'クレートと npm の部品のライセンス一覧'
$notice = @"
SnipSync $version - third-party components shipped next to SnipSync.exe

FFmpeg $ffVersion (libavcodec, libavdevice, libavformat, libavfilter, libavutil, libswresample, libswscale)
  License: GNU LGPL (FFmpeg-LICENSE.txt). Linked dynamically; the DLLs are unmodified and can be replaced.
  Source: https://github.com/FFmpeg/FFmpeg/tree/$ffCommit
  Windows build (lgpl-shared): https://github.com/BtbN/FFmpeg-Builds

auto-editor (auto-editor.exe, official release binary, SHA-256 $aeHash)
  https://github.com/WyattBlue/auto-editor

BIZ UDGothic / BIZ UDPGothic fonts: SIL Open Font License 1.1 (BIZ-UD-Gothic-OFL.txt)
BudouX models: Apache License 2.0 (BudouX-LICENSE.txt)

Rust crates and npm packages compiled into SnipSync.exe: THIRD-PARTY-RUST-NPM.txt
Native (C/C++) libraries statically linked into SnipSync.exe (sherpa-onnx, ONNX Runtime, whisper.cpp and others):
  THIRD-PARTY-NATIVE.txt
"@
Set-Content -Path (Join-Path $lic 'THIRD-PARTY-NOTICES.txt') -Value $notice -Encoding utf8

# ── 2. 製品版のビルド（Vulkan 版の文字起こし）。exe を作り、そのビルドの記録（cargo の JSON の出力）から、exe に静的に
#    リンクされたネイティブのライブラリのライセンス一覧を作ってから、インストーラーを作る（cargo tauri build の 2 段を分けた）。
#    -SkipBuild は、前回のビルドの記録を使う。
New-Item -ItemType Directory -Force $out | Out-Null
$messages = Join-Path $out 'cargo-messages.jsonl'
if (-not $SkipBuild) {
    if (-not $env:VULKAN_SDK) { $env:VULKAN_SDK = [Environment]::GetEnvironmentVariable('VULKAN_SDK', 'Machine') }
    if (-not $env:VULKAN_SDK) { throw 'VULKAN_SDK が無い。Vulkan SDK（winget の KhronosGroup.VulkanSDK）を入れる' }
    # 中間生成物を短いパスに置く（PITFALLS 2026-12-11 の Vulkan のパス長。考え方は cargo-vulkan.ps1 と同じ）
    $env:CARGO_BUILD_BUILD_DIR = '{cargo-cache-home}/b'
    Push-Location $desktop
    try {
        # 標準出力は cargo の JSON（と画面のビルドの表示）だけをファイルへ。進み具合とエラーは標準エラーに出る
        cargo tauri build --no-bundle --config src-tauri/tauri.release.conf.json --features $features `
            -- --message-format=json-render-diagnostics > $messages
        Assert-Exit 'cargo tauri build --no-bundle'
    } finally {
        Pop-Location
    }
}
if (-not (Test-Path $messages)) { throw "ビルドの記録が無い: $messages（-SkipBuild なしで作り直す）" }
# 知らないネイティブのライブラリ・版の変わったもの・ライセンス文の無いものがあれば止まる（スクリプトの NATIVE）
& $Python (Join-Path $repo 'scripts\native_licenses.py') --messages $messages --out (Join-Path $lic 'THIRD-PARTY-NATIVE.txt')
Assert-Exit 'ネイティブのライブラリのライセンス一覧'
if (-not $SkipBuild) {
    Push-Location $desktop
    try {
        cargo tauri bundle --config src-tauri/tauri.release.conf.json --features $features
        Assert-Exit 'cargo tauri bundle'
    } finally {
        Pop-Location
    }
}

# ── 3. 配布物を build/rust-release/ にまとめる
$release = Join-Path $rust 'target\release'
$exe = Join-Path $release 'SnipSync.exe'
$setupName = "SnipSync_${version}_x64-setup.exe"
$setup = Join-Path $release "bundle\nsis\$setupName"
foreach ($p in $exe, $setup) { if (-not (Test-Path $p)) { throw "見つからない: $p" } }

# vulkan-1.dll が遅延読み込みになっているか（ふつうの読み込みに入っていると、Vulkan のドライバーが無い PC で起動しない）
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$dumpbin = & $vswhere -latest -products * -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe' | Select-Object -First 1
if (-not $dumpbin) { throw 'dumpbin.exe が見つからない（Visual Studio の C++ ビルドツール）' }
$imports = & $dumpbin -nologo -imports $exe
Assert-Exit 'dumpbin'
$delayAt = ($imports | Select-String -SimpleMatch 'following delay load imports' | Select-Object -First 1).LineNumber
$vulkanAt = @($imports | Select-String -SimpleMatch 'vulkan-1.dll' | ForEach-Object LineNumber)
if (-not $delayAt -or $vulkanAt.Count -eq 0 -or ($vulkanAt | Where-Object { $_ -lt $delayAt })) {
    throw 'vulkan-1.dll が遅延読み込みになっていない（src-tauri/build.rs と --features vulkan を確かめる）'
}

# 自動更新の試験用の口（updater_cmd.rs の test_server）は、製品版に入れない。exe の中の名前の有無で確かめる。
$hasTestServer = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($exe)).Contains('SNIPSYNC_UPDATE_TEST_SERVER')
if ($hasTestServer -ne [bool]$UpdateTestServer) {
    throw "exe の試験用の口が、指定と合わない（入っている: $hasTestServer、-UpdateTestServer: $UpdateTestServer）: $exe"
}
Copy-Item $setup (Join-Path $out $setupName) -Force

$portable = Join-Path $out 'portable\SnipSync'
if (Test-Path (Join-Path $out 'portable')) { Remove-Item (Join-Path $out 'portable') -Recurse -Force }
New-Item -ItemType Directory -Force $portable | Out-Null
Copy-Item $exe $portable
Copy-Item (Join-Path $res '*') $portable -Recurse
$zipName = "SnipSync_${version}_x64-portable.zip"
Compress-Archive -Path $portable -DestinationPath (Join-Path $out $zipName) -CompressionLevel Optimal -Force

$sums = foreach ($name in $setupName, $zipName) {
    '{0}  {1}' -f (Get-FileHash (Join-Path $out $name) -Algorithm SHA256).Hash.ToLowerInvariant(), $name
}
Set-Content -Path (Join-Path $out 'SHA256SUMS.txt') -Value $sums -Encoding ascii
Get-ChildItem $out -File | Select-Object Name, @{ n = 'MB'; e = { [math]::Round($_.Length / 1MB, 1) } } | Format-Table -AutoSize
