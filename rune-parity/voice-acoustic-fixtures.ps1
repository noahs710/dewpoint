<#
.SYNOPSIS
File-only regression of the actual Windows command recognition path. No microphone,
audio output, BLE, network, or production app is used. The Windows TTS voices are
synthetic test signals, not evidence of natural-human recognition accuracy.
.EXAMPLE
pwsh ./rune-parity/voice-acoustic-fixtures.ps1 -TestExe C:\path\dewpoint_voice-tests.exe -Out C:\scratch\voice-corpus
#>
param(
    [Parameter(Mandatory)][string]$TestExe,
    [Parameter(Mandatory)][string]$Out,
    [switch]$PositiveOnly
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$exe = (Resolve-Path -LiteralPath $TestExe).Path
$listing = & $exe --list
if ($LASTEXITCODE -ne 0 -or !($listing -match 'sapi::tests::recognizes_quiet_command')) {
    throw 'Expected the Dewpoint voice test executable, with its file-only fixture test.'
}
if (!$PositiveOnly -and !($listing -match 'sapi::tests::rejects_unaddressed_audio')) {
    throw 'This build lacks the negative fixture test; use -PositiveOnly for historical baselines.'
}
if (Test-Path -LiteralPath $Out) { throw 'Choose a new evidence directory; existing runs are immutable.' }
$dir = (New-Item -ItemType Directory -Path $Out).FullName
Add-Type -AssemblyName System.Speech
$format = [System.Speech.AudioFormat.SpeechAudioFormatInfo]::new(
    16000,[System.Speech.AudioFormat.AudioBitsPerSample]::Sixteen,[System.Speech.AudioFormat.AudioChannel]::Mono)
$cases = @(
    @{ id='david-curves'; voice='Microsoft David Desktop'; text='Puff co, open curves.'; expected='open curves' },
    @{ id='zira-settings'; voice='Microsoft Zira Desktop'; text='Puff co, open settings.'; expected='open settings' },
    @{ id='david-hud'; voice='Microsoft David Desktop'; text='Hey Puff co, open HUD.'; expected='open hud' },
    @{ id='zira-curves'; voice='Microsoft Zira Desktop'; text='Puff co, open curves.'; expected='open curves' },
    @{ id='zira-bare'; voice='Microsoft Zira Desktop'; text='Open settings.' },
    @{ id='david-bare'; voice='Microsoft David Desktop'; text='Open curves.' },
    @{ id='zira-lookalike'; voice='Microsoft Zira Desktop'; text='Hey popcorn, open settings.' },
    @{ id='david-lookalike'; voice='Microsoft David Desktop'; text='Hey puppy, open curves.' },
    @{ id='wrong-family'; voice='Microsoft David Desktop'; text='Carta, open settings.' },
    @{ id='unrelated'; voice='Microsoft Zira Desktop'; text='There are some interesting temperatures in the weather forecast today.' }
)
if ($PositiveOnly) { $cases = @($cases | Where-Object { $_.Contains('expected') }) }
function Write-Fixture($case) {
    $wav = Join-Path $dir ($case.id+'.wav')
    $s = [System.Speech.Synthesis.SpeechSynthesizer]::new()
    try {
        $s.SelectVoice($case.voice)
        $s.SetOutputToWaveFile($wav,$format)
        $s.Speak($case.text)
    } finally { $s.Dispose() }
    $bytes = [IO.File]::ReadAllBytes($wav)
    if ([Text.Encoding]::ASCII.GetString($bytes,0,4) -ne 'RIFF' -or
        [Text.Encoding]::ASCII.GetString($bytes,8,4) -ne 'WAVE') { throw 'Expected PCM WAVE' }
    $offset = 12
    while ($offset+8 -le $bytes.Length) {
        $size = [BitConverter]::ToUInt32($bytes,$offset+4)
        if ($size -gt ($bytes.Length-$offset-8)) { throw 'Malformed WAVE chunk' }
        if ([Text.Encoding]::ASCII.GetString($bytes,$offset,4) -eq 'data') {
            if (!$size -or ($size%2) -ne 0) { throw 'Malformed PCM data' }
            $pcm = Join-Path $dir ($case.id+'.pcm')
            [IO.File]::WriteAllBytes($pcm,[byte[]]$bytes[($offset+8)..($offset+7+$size)])
            return $pcm
        }
        $offset += 8+$size+($size%2)
    }
    throw 'Missing PCM data'
}
$results = @()
$previous = @{}
foreach($key in @('DEWPOINT_TEST_PCM','DEWPOINT_TEST_PHRASE','DEWPOINT_TEST_NEGATIVE_PCM')) {
    $previous[$key] = [Environment]::GetEnvironmentVariable($key,'Process')
}
try {
    foreach($case in $cases) {
        $pcm = Write-Fixture $case
        $positive = $case.Contains('expected')
        if($positive) {
            $env:DEWPOINT_TEST_PCM = $pcm
            $env:DEWPOINT_TEST_PHRASE = $case.expected
            $test = 'sapi::tests::recognizes_quiet_command'
        } else {
            $env:DEWPOINT_TEST_NEGATIVE_PCM = $pcm
            $test = 'sapi::tests::rejects_unaddressed_audio'
        }
        $log = Join-Path $dir ($case.id+'.log')
        & $exe --ignored --exact $test --nocapture 2>&1 | Out-File -Encoding utf8 $log
        $code = $LASTEXITCODE
        $actual = Get-Content -LiteralPath $log -Raw
        $pass = $code -eq 0 -and $actual -match '1 passed; 0 failed'
        $results += [pscustomobject]@{
            id=$case.id; voice=$case.voice; text=$case.text; expected=$case.expected
            positive=$positive; pass=$pass; exit_code=$code
            pcm_sha256=(Get-FileHash -LiteralPath $pcm -Algorithm SHA256).Hash
        }
        Write-Host "$($case.id): $pass"
    }
} finally {
    foreach($key in $previous.Keys) { [Environment]::SetEnvironmentVariable($key,$previous[$key],'Process') }
}
$receipt = [pscustomobject]@{
    scope='synthetic file-only TTS through native Windows SAPI test backend; not human WER'
    executable_sha256=(Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
    cases=$results
}
$receipt | ConvertTo-Json -Depth 5 | Set-Content -Encoding utf8 (Join-Path $dir 'receipt.json')
if ($results | Where-Object { !$_.pass }) { exit 1 }
