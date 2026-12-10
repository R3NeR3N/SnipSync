# Speech samples for the VAD / diarization comparison (scripts/golden_diarize.py and
# rust/crates/snipsync-diarize/tests/models.rs). Run with pwsh 7: Windows PowerShell 5.1 sees only the
# three "Desktop" voices, and the Japanese male voice (Ichiro) is not among them.
#
#   pwsh -NoProfile -File scripts/speech_samples.ps1 <spec.json>
#
# spec.json (UTF-8): [{"out": "C:/.../a.wav", "voice": "Microsoft Haruka", "rate": 0, "text": "..."}, ...]
# Each item becomes a 16 kHz mono 16-bit WAV. ASCII only in this file (no BOM needed).
param([Parameter(Mandatory = $true)][string]$Spec)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Speech
$items = Get-Content -LiteralPath $Spec -Encoding UTF8 -Raw | ConvertFrom-Json
$fmt = New-Object System.Speech.AudioFormat.SpeechAudioFormatInfo(16000,
    [System.Speech.AudioFormat.AudioBitsPerSample]::Sixteen, [System.Speech.AudioFormat.AudioChannel]::Mono)
foreach ($it in $items) {
    $s = New-Object System.Speech.Synthesis.SpeechSynthesizer
    try {
        $s.SelectVoice($it.voice)
        $s.Rate = [int]$it.rate
        $s.SetOutputToWaveFile($it.out, $fmt)
        $s.Speak([string]$it.text)
    } finally {
        $s.Dispose()
    }
}
