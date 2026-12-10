# 文字起こしの比較用の音声（rust/golden/asr/ja.wav・en.wav）と、音声合成の語の時刻（*_tts.json）を作る。
#
#   powershell.exe -NoProfile -File scripts\make_asr_samples.ps1 rust\golden\asr
#
# Windows の音声合成（System.Speech）を使う。PowerShell 7 では System.Speech の型が読めないので、Windows PowerShell 5.1
# （powershell.exe）で走らせる。5.1 は BOM の無いファイルを日本語として読まないので、このファイルは BOM 付きの UTF-8 にしてある。
# 声は「Microsoft Haruka Desktop」（日本語）と「Microsoft Zira Desktop」（英語）。16 kHz・16 ビット・モノラル。
# 語の時刻は SpeakProgress の AudioPosition（その語を読み始めた時刻、ミリ秒）。
# 続けて scripts/golden_whisper.py --asr rust/golden/asr base で、faster-whisper の結果（*_faster_base.json）を書く。
param([Parameter(Mandatory = $true)][string]$OutDir)
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Speech
Add-Type -ReferencedAssemblies System.Speech -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Speech.AudioFormat;
using System.Speech.Synthesis;
using System.Text;

public static class SnipTts
{
    // parts: 読む文。"#break:" で始まるものは、その長さ（ミリ秒）の間。
    public static void Make(string voice, string culture, string[] parts, string wavPath, string jsonPath)
    {
        var events = new List<string>();
        using (var s = new SpeechSynthesizer())
        {
            s.SelectVoice(voice);
            s.Rate = 0;
            s.SetOutputToWaveFile(wavPath, new SpeechAudioFormatInfo(16000, AudioBitsPerSample.Sixteen, AudioChannel.Mono));
            var pb = new PromptBuilder(new CultureInfo(culture));
            foreach (var p in parts)
            {
                if (p.StartsWith("#break:"))
                {
                    pb.AppendBreak(TimeSpan.FromMilliseconds(int.Parse(p.Substring(7))));
                }
                else
                {
                    pb.AppendText(p);
                }
            }
            s.SpeakProgress += (o, e) =>
            {
                events.Add(string.Format(CultureInfo.InvariantCulture,
                    "{{\"ms\":{0},\"text\":\"{1}\",\"pos\":{2},\"len\":{3}}}",
                    (long)e.AudioPosition.TotalMilliseconds, Esc(e.Text), e.CharacterPosition, e.CharacterCount));
            };
            s.Speak(pb);
            s.SetOutputToNull();
        }
        File.WriteAllText(jsonPath, "[\n" + string.Join(",\n", events) + "\n]\n", new UTF8Encoding(false));
    }

    static string Esc(string t)
    {
        return t.Replace("\\", "\\\\").Replace("\"", "\\\"");
    }
}
'@
New-Item -ItemType Directory -Force $OutDir | Out-Null
$OutDir = (Resolve-Path $OutDir).Path

$ja = @(
    "こんにちは。今日は、動画の無音を自動でカットするアプリについて説明します。",
    "#break:1000",
    "字幕は、カットしたあとの音声から作るので、映像とずれません。",
    "#break:700",
    "話者が二人いる場合は、話者ごとに名前を付けることもできます。",
    "#break:1500",
    "最後に、書き出したファイルを、編集ソフトに読み込んでください。"
)
$en = @(
    "Hello, and welcome. Today I will explain an application that removes silence from videos automatically.",
    "#break:1000",
    "Subtitles are made from the edited audio, so they stay in sync with the picture.",
    "#break:700",
    "If there are two speakers, each one can be given a name.",
    "#break:1500",
    "Finally, import the exported file into your editing software."
)
[SnipTts]::Make("Microsoft Haruka Desktop", "ja-JP", $ja, (Join-Path $OutDir "ja.wav"), (Join-Path $OutDir "ja_tts.json"))
[SnipTts]::Make("Microsoft Zira Desktop", "en-US", $en, (Join-Path $OutDir "en.wav"), (Join-Path $OutDir "en_tts.json"))
Get-ChildItem $OutDir | Select-Object Name, Length
