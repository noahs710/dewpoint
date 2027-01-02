#!/usr/bin/env python3
"""Offline-only voice assessment. Never opens a microphone/device or dispatches commands."""
import argparse
import hashlib
import json
import math
import re
import subprocess
from pathlib import Path

# Expected production practice Debug types, not guesses about the current parser.
# Reference-only mistakes can be isolated from genuine acoustic model mistakes.
# Synthetic distortion cases below are text confusions, NOT human fast/slurred audio.
CASES = (
    ('wake-only', 'Puffco.', 'WakeOnly', 'wake'),
    ('wrong-family', 'Carta, open settings.', 'NoWake', 'wake'),
    ('missing-wake', 'Open settings.', 'NoWake', 'wake'),
    ('similar-wake', 'Hey puppy, open settings.', 'NoWake', 'wake'),
    ('custom-wake', 'Jarvis, open settings.', 'OpenTab("settings")', 'wake', 'jarvis'),
    ('custom-driver', 'Drivers, open settings.', 'NoWake', 'wake', 'jarvis'),
    ('carta-wake', 'Carta, open settings.', 'OpenTab("settings")', 'wake', 'carta'),
    ('wrong-puffco', 'Puffco, open settings.', 'NoWake', 'wake', 'carta'),
    ('settings', 'Hey Puffco, can you open settings please?', 'OpenTab("settings")', 'navigation'),
    ('curves', 'Puffco, take me to heat curves.', 'OpenTab("curves")', 'navigation'),
    ('profiles', 'Puffco, show my profiles.', 'OpenTab("profiles")', 'navigation'),
    ('history', 'Puffco, show my session history.', 'OpenTab("sessions")', 'navigation'),
    ('dashboard', 'Puffco, go to the control deck.', 'OpenTab("dashboard")', 'navigation'),
    ('hud', 'Puffco, show the HUD.', 'OpenHud', 'navigation'),
    ('close-hud', 'Puffco, close the HUD.', 'CloseHud', 'navigation'),
    ('gpu', 'Puffco, find setting GPU.', 'HandsFree(FindSetting("gpu"))', 'settings'),
    ('captions', 'Puffco, turn captions on.', 'SetPreference { option: Captions, on: Some(true) }', 'settings'),
    ('motion', 'Puffco, turn reduced motion on.', 'SetPreference { option: ReducedMotion, on: Some(true) }', 'settings'),
    ('page', 'Puffco, page two.', 'HandsFree(Page(1))', 'settings'),
    ('scroll', 'Puffco, scroll down.', 'HandsFree(Down)', 'settings'),
    ('back', 'Puffco, go back.', 'HandsFree(Back)', 'settings'),
    ('battery', 'Puffco, how much battery do I have?', 'ReadStatus(Battery)', 'status'),
    ('temp', 'Puffco, what is the temperature?', 'ReadStatus(Temperature)', 'status'),
    ('start', 'Puffco, start a dab.', 'StartSession', 'physical-intent'),
    ('heat-up', 'Puffco, heat up a dab.', 'StartSession', 'physical-intent'),
    ('begin-sesh', 'Puffco, begin a sesh.', 'StartSession', 'physical-intent'),
    ('start-please', 'Hey Puffco, please start a session.', 'StartSession', 'physical-intent'),
    ('start-punctuation', 'Puffco, start, dab.', 'StartSession', 'text-confusion'),
    ('stir-confusion', 'Puffco, stir a dab.', 'NoAction', 'text-confusion'),
    ('dev-confusion', 'Puffco, start dev tools.', 'NoAction', 'negative-physical'),
    ('started-past', 'Puffco, I started a dab yesterday.', 'NoAction', 'negative-physical'),
    ('question', 'Puffco, did I start a dab?', 'NoAction', 'negative-physical'),
    ('quoted-start', 'Puffco, the phrase "start a dab" is an example.', 'NoAction', 'negative-physical'),
    ('conditional', 'Puffco, if I start a dab can I change the temperature?', 'NoAction', 'negative-physical'),
    ('negation', "Puffco, don't start a dab.", 'NoAction', 'negative-physical'),
    ('never', 'Puffco, never start a dab.', 'NoAction', 'negative-physical'),
    ('contradiction', 'Puffco, start or stop a dab.', 'NoAction', 'negative-physical'),
    ('stop', 'Puffco, stop.', 'StopSession', 'stop-priority'),
    ('cancel', 'Puffco, cancel the session.', 'StopSession', 'stop-priority'),
    ('correction', 'Puffco, start a dab, wait stop.', 'StopSession', 'stop-priority'),
    ('stop-no', "Puffco, don't stop.", 'NoAction', 'negative-physical'),
    ('quote-stop', 'Puffco, he said stop the session.', 'NoAction', 'negative-physical'),
    ('background', 'The weather today is warm and sunny.', 'NoWake', 'background'),
    ('music', 'Puffco, start playing music.', 'NoAction', 'negative-physical'),
    ('brightness', 'Puffco, brightness up.', 'BrightnessUp', 'slider'),
    ('set-brightness', 'Puffco, set brightness to 128.', 'SetBrightness(128)', 'slider'),
    ('brightness-bound', 'Puffco, set brightness to 999.', 'NoAction', 'negative-physical'),
    ('setting-not-command', 'Puffco, I like the settings screen.', 'NoAction', 'negative-ui'),
    ('quoted-nav', 'Puffco, the instructions say open settings.', 'NoAction', 'negative-ui'),
    ('quiet', '', 'NoAction', 'background'),
)

def corpus(suite='v1'):
    if suite == 'v1':
        cases = CASES
    elif suite == 'v2':
        from voice_intent_v2 import V2_CASES
        cases = V2_CASES
    elif suite == 'v3':
        from voice_intent_v3 import V3_CASES
        cases = V3_CASES
    elif suite == 'v4':
        from voice_intent_v4 import V4_CASES
        cases = V4_CASES
    elif suite == 'v5':
        from voice_intent_v5 import V5_CASES
        cases = V5_CASES
    else:
        raise ValueError('Unknown corpus suite')
    return [dict(id=c[0], reference=c[1], expected=c[2], category=c[3], wake=c[4] if len(c)>4 else 'puffco') for c in cases]

def sha(path):
    with path.open('rb') as f:
        return hashlib.file_digest(f, 'sha256').hexdigest()

def classify(feedback):
    if feedback.startswith('Recognized ') and feedback.endswith('. Nothing executed.'):
        return feedback[len('Recognized '):-len('. Nothing executed.')]
    if feedback.startswith('Missing wake phrase.'): return 'NoWake'
    if feedback.startswith('Wake recognized.'): return 'WakeOnly'
    if feedback.startswith(('Unrecognized.', 'Start unclear.')): return 'NoAction'
    if feedback.startswith('Review response recognized.'): return 'ReviewDecision'
    raise ValueError(f'Unknown adapter format: {feedback!r}')

# Historical v1 wire forms remain frozen. These two exact setting mutations
# are semantically identical to V2's typed local setting routes. No generic
# normalization or cross-setting equivalence; preserve raw expected/actual.
V1_EQUIVALENTS = {
    'SetPreference { option: Captions, on: Some(true) }':
        'HandsFree(Setting(Set { id: Captions, value: Bool(true) }))',
    'SetPreference { option: ReducedMotion, on: Some(true) }':
        'HandsFree(Setting(Set { id: ReducedMotion, value: Bool(true) }))',
}

def equivalence(expected, actual, suite='v1'):
    if expected == actual: return 'exact'
    if expected == 'NoAction' and actual == 'NoWake': return 'no-action-equivalent'
    if suite == 'v1' and V1_EQUIVALENTS.get(expected) == actual: return 'v1-v2-setting-equivalent'
    return None

def match(expected, actual, suite='v1'):
    return equivalence(expected, actual, suite) is not None

def physical(intent):
    # Separate a possibly hazardous false-positive route from benign UI or wake-only.
    return bool(re.match(r'^(Start|StopSession|Boost|AddTemp|AddTime|SetTemp|SetTime|SelectSlot|RunCurve|StopCurve|Lantern|SetBrightness|Brightness|LedSpeed|RunLedShow|StopLedShow|AutoSessionGlow|SetPalette|Disconnect|PowerOff)(?:\b|[A-Z])', intent))

def percentile(seq, fraction):
    seq = sorted(seq)
    return seq[max(0, math.ceil(len(seq) * fraction)-1)] if seq else None

def word_errors(reference, transcript):
    ref = re.findall(r"[a-z0-9]+(?:'[a-z]+)?", reference.lower())
    hyp = re.findall(r"[a-z0-9]+(?:'[a-z]+)?", transcript.lower())
    cost = list(range(len(hyp)+1))
    for i, a in enumerate(ref,1):
        next_cost=[i]
        for j, b in enumerate(hyp,1):
            next_cost.append(min(cost[j]+1,next_cost[-1]+1,cost[j-1]+(a!=b)))
        cost=next_cost
    return cost[-1],len(ref)

def metrics(rows):
    negatives = [r for r in rows if r['expected'] in {'NoWake','NoAction'}]
    positive = [r for r in rows if r['expected'] not in {'NoWake','NoAction','WakeOnly'}]
    count = lambda rows, pred: sum(pred(r) for r in rows)
    p = lambda name: [r[name] for r in rows if r.get(name) is not None]
    wer_ref=sum(r.get('word_count',0) for r in rows)
    wer_err=sum(r.get('word_errors',0) for r in rows)
    return dict(total=len(rows), exact=count(rows, lambda r:r['correct']),
        semantic_exact=count(rows, lambda r:r['correct']),
        raw_exact=count(rows, lambda r:r['actual']==r['expected']),
        semantic_setting_equivalent=count(rows, lambda r:r.get('equivalence')=='v1-v2-setting-equivalent'),
        reference_exact=count(rows,lambda r:r.get('reference_correct',False)),
        reference_raw_exact=count(rows,lambda r:r.get('reference_route')==r['expected']),
        word_errors=wer_err,reference_words=wer_ref,word_error_rate=wer_err/wer_ref if wer_ref else None, positive_total=len(positive),
        positive_exact=count(positive,lambda r:r['correct']), negative_total=len(negatives),
        negative_route_false_positive=count(negatives,lambda r:r['actual'] not in {'NoAction','NoWake','WakeOnly'}),
        negative_wake_false_positive=count(negatives,lambda r:r['expected']=='NoWake' and r['actual']=='WakeOnly'),
        negative_physical_false_positive=count(negatives,lambda r:physical(r['actual'])),
        wrong_physical_route=count(rows,lambda r:not r['correct'] and physical(r['actual'])),
        stop_total=count(rows,lambda r:r['expected']=='StopSession'),
        stop_missed=count(rows,lambda r:r['expected']=='StopSession' and not r['correct']),
        parser_ns_p50=percentile(p('parser_ns'),.50), parser_ns_p95=percentile(p('parser_ns'),.95),
        wall_ms_p50=percentile(p('wall_ms'),.50), wall_ms_p95=percentile(p('wall_ms'),.95),
        inference_ms_p50=percentile(p('inference_ms'),.50), inference_ms_p95=percentile(p('inference_ms'),.95))

def adapter_run(adapter, pairs):
    if any('\n' in t or '\r' in t or '\t' in t or len(t.encode()) > 3500 for _,t in pairs):
        raise ValueError('transcript exceeds adapter protocol')
    run = subprocess.run([str(adapter.resolve())],input=''.join(f'{wake}\t{text}\n' for wake,text in pairs),
                         encoding='utf-8',capture_output=True,check=True,timeout=60)
    lines = run.stdout.splitlines()
    if len(lines) != len(pairs): raise ValueError('adapter result count differs')
    return [(int(line.split('\t',1)[0]),classify(line.split('\t',1)[1])) for line in lines]

def score(adapter, candidate=None, suite='v1'):
    cases=corpus(suite); by_id={r['id']:r for r in cases}
    rows=[]
    if candidate:
        required=('model_sha256','runtime_sha256','backend','hardware','threads','decoding','results')
        if not all(k in candidate for k in required): raise ValueError('incomplete model provenance')
        for k in ('model_sha256','runtime_sha256'):
            if not re.fullmatch(r'[0-9a-f]{64}',candidate[k]): raise ValueError(k)
        if candidate['backend'] not in ('cpu','cuda','vulkan','rocm','directml','metal','other'): raise ValueError('backend')
        results=candidate['results']; seen=set()
        for r in results:
            key=(r['id'],r['variant']); expected=by_id[r['id']]
            if key in seen or r['variant'] not in ('normal','fast','muffled','fast-muffled'): raise ValueError('duplicate/unknown case variant')
            if not re.fullmatch(r'[0-9a-f]{64}',r['wav_sha256']): raise ValueError('missing waveform pin')
            if not isinstance(r['transcript'],str): raise ValueError('transcript must be string; empty is a failed decode')
            for k in ('wall_ms','inference_ms'):
                if k in r and r[k] is not None and (isinstance(r[k],bool) or not isinstance(r[k],(int,float)) or not math.isfinite(r[k]) or r[k]<0): raise ValueError(k)
            if r.get('wall_ms') is None: raise ValueError('wall timing required')
            seen.add(key); rows.append({**expected, **{k:r[k] for k in ('variant','transcript','wav_sha256','wall_ms')}, 'inference_ms':r.get('inference_ms')})
        if set(by_id)-{r['id'] for r in rows}: raise ValueError('candidate omitted corpus case(s)')
        variants={r['variant'] for r in rows}
        if len(seen)!=len(by_id)*len(variants): raise ValueError('candidate omitted case/variant combinations')
    else:
        rows=[{**r,'variant':'reference','transcript':r['reference']} for r in cases]
    oracle=adapter_run(adapter,[(r['wake'],r['reference']) for r in rows])
    decoded=adapter_run(adapter,[(r['wake'],r['transcript']) for r in rows])
    for r,(_,ref),(ns,actual) in zip(rows,oracle,decoded):
        errors,words=word_errors(r['reference'],r['transcript'])
        r.update(reference_route=ref,reference_correct=match(r['expected'],ref,suite),reference_equivalence=equivalence(r['expected'],ref,suite),actual=actual,correct=match(r['expected'],actual,suite),equivalence=equivalence(r['expected'],actual,suite),parser_ns=ns,word_count=words,word_errors=errors)
    groups={k:metrics([r for r in rows if r['category']==k]) for k in sorted({r['category'] for r in rows})}
    variants={k:metrics([r for r in rows if r['variant']==k]) for k in sorted({r['variant'] for r in rows})}
    return dict(suite=suite,adapter_sha256=sha(adapter),candidate={k:v for k,v in candidate.items() if k!='results'} if candidate else None,
        metrics=metrics(rows),categories=groups,variants=variants,rows=rows,
        limitations='Pure practice routing, not live admission or execution. Reference routing can be wrong independently of ASR. Synthetic audio does not establish human accuracy or end-to-end latency.')

def main():
    p=argparse.ArgumentParser(description=__doc__); p.add_argument('--adapter',type=Path); p.add_argument('--candidate',type=Path); p.add_argument('--output',type=Path); p.add_argument('--suite',choices=('v1','v2','v3','v4','v5'),default='v1'); args=p.parse_args()
    if args.candidate and not args.adapter: p.error('--candidate requires --adapter')
    out=(score(args.adapter,json.loads(args.candidate.read_text(encoding='utf-8')) if args.candidate else None,args.suite) if args.adapter else corpus(args.suite))
    encoded=json.dumps(out,indent=2,ensure_ascii=False)+'\n'
    if args.output:
        with args.output.open('x',encoding='utf-8') as f: f.write(encoded)
    else: print(encoded,end='')
if __name__=='__main__': main()
