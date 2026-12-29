#!/usr/bin/env python3
"""Generate deterministic file-only normal/fast and filtered synthetic WAV fixtures.
No live audio, input device, audio playback or user-provided recording is accepted.
"""
import argparse
import array
import json
import os
from pathlib import Path
import subprocess
import sys
import wave
from voice_intent_eval import corpus, sha

ROOT=Path(__file__).resolve().parents[1]
SCRIPT=r'''
param([Parameter(Mandatory=$true)][string]$Manifest)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Speech
$format=[System.Speech.AudioFormat.SpeechAudioFormatInfo]::new(16000,[System.Speech.AudioFormat.AudioBitsPerSample]::Sixteen,[System.Speech.AudioFormat.AudioChannel]::Mono)
$rows=Get-Content -LiteralPath $Manifest -Encoding UTF8 -Raw | ConvertFrom-Json
foreach ($row in $rows) {
    $s=[System.Speech.Synthesis.SpeechSynthesizer]::new()
    try {
        $s.SelectVoice($row.voice)
        $s.Rate=$row.rate
        $s.SetOutputToWaveFile($row.wav,$format)
        $s.Speak($row.reference)
    } finally { $s.Dispose() }
}
'''

def lowpass_compressed(samples):
    # Two cascaded fixed-point one-pole lowpasses (~1 kHz each, not a speech model).
    # Mild soft-knee compression reduces consonant edge prominence. No randomness.
    a=b=0; out=array.array('h')
    for sample in samples:
        a+=(sample-a)*2//5; b+=(a-b)*2//5
        sign=-1 if b<0 else 1; magnitude=abs(b)
        if magnitude>8000: magnitude=8000+(magnitude-8000)//3
        out.append(sign*magnitude)
    return out

def transformed(src,dst):
    with wave.open(str(src),'rb') as inp:
        if (inp.getnchannels(),inp.getsampwidth(),inp.getframerate(),inp.getcomptype())!=(1,2,16000,'NONE'):
            raise ValueError('Expected mono 16 kHz PCM')
        n=inp.getnframes()
        if not 0<n<=160000: raise ValueError('Fixture audio outside bounds')
        samples=array.array('h'); samples.frombytes(inp.readframes(n))
        if sys.byteorder!='little': samples.byteswap()
        samples=lowpass_compressed(samples)
        if sys.byteorder!='little': samples.byteswap()
    with wave.open(str(dst),'wb') as f:
        f.setparams((1,2,16000,0,'NONE','not compressed')); f.writeframes(samples.tobytes())

def main():
    p=argparse.ArgumentParser(description=__doc__); p.add_argument('--output',type=Path,required=True)
    p.add_argument('--suite',choices=('v1','v2','v3','v4'),default='v1'); p.add_argument('--voice',choices=('Microsoft David Desktop','Microsoft Zira Desktop'),required=True); args=p.parse_args()
    if os.name!='nt': p.error('Windows file-only synthesis required')
    out=args.output.resolve(); base=(ROOT/'work'/'ci-diagnostics').resolve()
    if not out.is_relative_to(base) or out==base or out.exists(): p.error('Use new work/ci-diagnostics output child')
    out.mkdir(parents=True); wav=out/'wav'; wav.mkdir()
    rows=[]
    for c in corpus(args.suite):
        for variant,rate in [('normal',0),('fast',5)]:
            rows.append({**c,'voice':args.voice,'variant':variant,'rate':rate,'wav':str(wav/f"{c['id']}-{variant}.wav")})
    synth=out/'synthesize.ps1'; synth.write_text(SCRIPT,encoding='utf-8')
    plan=out/'synthesis.json'; plan.write_text(json.dumps([r for r in rows if r['reference']],indent=2),encoding='utf-8')
    subprocess.run(['powershell.exe','-NoProfile','-NonInteractive','-File',str(synth),'-Manifest',str(plan)],check=True,timeout=180,capture_output=True,creationflags=subprocess.CREATE_NO_WINDOW)
    records=[]
    for row in rows:
        src=Path(row['wav'])
        if not row['reference']:
            with wave.open(str(src),'wb') as f:
                f.setparams((1,2,16000,0,'NONE','not compressed')); f.writeframes(b'\0'*32000)
        variant='muffled' if row['variant']=='normal' else 'fast-muffled'
        dst=wav/f"{row['id']}-{variant}.wav"; transformed(src,dst)
        for name,path in [(row['variant'],src),(variant,dst)]:
            with wave.open(str(path),'rb') as f: duration_ms=f.getnframes()*1000/f.getframerate()
            records.append(dict(id=row['id'],variant=name,wav=str(path),wav_sha256=sha(path),duration_ms=duration_ms))
    (out/'wav_manifest.json').write_text(json.dumps(dict(suite=args.suite,voice=args.voice,rate_fast=5,transform='fixed-point 2-pole lowpass and soft-knee peak compressor',fixtures=records),indent=2),encoding='utf-8')
    print(f'{len(records)} synthetic WAV fixtures created; no microphone or speakers used')
if __name__=='__main__': main()
