from pathlib import Path
import importlib.util
import unittest
from unittest.mock import patch
import array
import sys

sys.path.insert(0,str(Path(__file__).resolve().parent))
from voice_intent_acoustic import lowpass_compressed

spec=importlib.util.spec_from_file_location('voice_intent_eval',Path(__file__).with_name('voice_intent_eval.py'))
m=importlib.util.module_from_spec(spec); spec.loader.exec_module(m)

class IntentEvaluationTests(unittest.TestCase):
    def test_corpus_is_unique_and_has_both_positive_and_negative(self):
        rows=m.corpus()
        self.assertEqual(len(rows),len({r['id'] for r in rows}))
        self.assertGreaterEqual(len(rows),45)
        self.assertEqual({r['wake'] for r in rows},{'puffco','carta','jarvis'})
        self.assertGreaterEqual(sum(r['expected'] in {'NoWake','NoAction'} for r in rows),15)
    def test_v2_is_separate_and_covers_typed_settings(self):
        original=m.corpus(); held_out=m.corpus('v2')
        self.assertEqual(len(original),50)
        self.assertGreaterEqual(len(held_out),50)
        self.assertEqual(len({r['id'] for r in held_out}),len(held_out))
        self.assertFalse({r['id'] for r in original}&{r['id'] for r in held_out})
        typed=[r['expected'] for r in held_out if r['expected'].startswith('HandsFree(Setting(')]
        self.assertGreaterEqual(len(typed),25)
        self.assertTrue(any('Read(' in x for x in typed))
        self.assertTrue(any('Adjust {' in x for x in typed))
        self.assertEqual(len([r for r in held_out if r['expected']=='StartSession']),4)
        self.assertEqual(len([r for r in held_out if r['expected']=='StopSession']),1)
        self.assertFalse(any(m.physical(x) for x in typed))
        with self.assertRaises(ValueError): m.corpus('x')
    def test_v3_appearance_is_held_out_and_typed(self):
        prior=m.corpus()+m.corpus('v2'); rows=m.corpus('v3')
        self.assertEqual(len(prior),108)
        self.assertEqual(len(rows),len({r['id'] for r in rows}))
        self.assertFalse({r['id'] for r in prior}&{r['id'] for r in rows})
        positive=[r['expected'] for r in rows if r['expected'].startswith('HandsFree(Setting(')]
        self.assertGreaterEqual(len(positive),16)
        for setting in ('BackdropBlur','GlassTint','GlassReflections','HudGlassStyle','HudTint','HudReflection','WindowOpacity','HudOpacity'):
            self.assertTrue(any(f'id: {setting},' in x for x in positive),setting)
            self.assertIn(f'HandsFree(Setting(Read({setting})))',positive)
        self.assertGreaterEqual(sum(r['expected'] in {'NoAction','NoWake'} for r in rows),10)
        self.assertFalse(any(m.physical(x) for x in positive))
    def test_v4_general_is_a_disjoint_local_only_surface(self):
        prior=m.corpus()+m.corpus('v2')+m.corpus('v3'); rows=m.corpus('v4')
        self.assertEqual(len(prior),145)
        self.assertEqual(len(rows),16)
        self.assertEqual(len({r['id'] for r in rows}),16)
        self.assertFalse({r['id'] for r in prior}&{r['id'] for r in rows})
        expected={r['expected'] for r in rows}
        for name in ('AutoRecord','NotifyUnlocks','LiveScoring','MinimizeToTray'):
            self.assertIn(f'HandsFree(Setting(Read({name})))',expected)
            self.assertIn(f'HandsFree(Setting(Set {{ id: {name}, value: Bool(true) }}))',expected)
            self.assertIn(f'HandsFree(Setting(Set {{ id: {name}, value: Bool(false) }}))',expected)
        self.assertEqual(sum(r['expected']=='NoAction' for r in rows),4)
        self.assertFalse(any(m.physical(r['expected']) for r in rows))
    def test_v5_conversational_requests_and_negative_cases_are_disjoint(self):
        prior = sum((m.corpus(f'v{i}') for i in range(1, 5)), [])
        rows = m.corpus('v5')
        self.assertGreaterEqual(len(rows), 157)
        self.assertEqual(len({r['id'] for r in rows}), len(rows))
        self.assertFalse({r['id'] for r in prior} & {r['id'] for r in rows})
        self.assertGreaterEqual(sum(r['expected'] in {'NoAction', 'NoWake'} for r in rows), 59)
        for phrase in ('Puffco lights then stop', 'Puffco mood lights then stop', 'Puffco my sessions then stop'):
            self.assertEqual(next(r['expected'] for r in rows if r['reference'] == phrase), 'NoAction')

    def test_v1_equivalence_is_explicit_and_never_cross_setting(self):
        expected='SetPreference { option: Captions, on: Some(true) }'
        actual='HandsFree(Setting(Set { id: Captions, value: Bool(true) }))'
        self.assertEqual(m.equivalence(expected,actual),'v1-v2-setting-equivalent')
        self.assertIsNone(m.equivalence(expected,actual,'v2'))
        self.assertIsNone(m.equivalence(expected,actual.replace('true','false')))
        self.assertIsNone(m.equivalence(expected,actual.replace('Captions','ReducedMotion')))
        self.assertEqual(m.metrics([dict(expected=expected,actual=actual,correct=True,equivalence='v1-v2-setting-equivalent')])['raw_exact'],0)
    def test_parser_feedback_is_not_a_device_receipt(self):
        self.assertEqual(m.classify('Recognized StartSession. Nothing executed.'),'StartSession')
        self.assertEqual(m.classify('Start unclear. Try: puffco, start a dab.'),'NoAction')
        with self.assertRaises(ValueError): m.classify('Started heating')
    def test_false_positive_and_stop_metrics_are_separate(self):
        def row(expected,actual): return dict(expected=expected,actual=actual,correct=m.match(expected,actual),parser_ns=100)
        rows=[row('NoWake','WakeOnly'),row('NoAction','OpenHud'),row('NoAction','StartSession'),row('StopSession','StartSession'),row('StopSession','StopSession'),row('OpenHud','OpenHud')]
        result=m.metrics(rows)
        self.assertEqual(result['negative_route_false_positive'],2)
        self.assertEqual(result['negative_physical_false_positive'],1)
        self.assertEqual(result['negative_wake_false_positive'],1)
        self.assertEqual(result['wrong_physical_route'],2)
        self.assertEqual(result['stop_missed'],1)
        self.assertEqual(result['positive_exact'],2)
        self.assertIsNone(result['wall_ms_p95'])
    def test_word_errors_are_separate_from_intent(self):
        self.assertEqual(m.word_errors('Puffco, start a dab.','Puffco, stir a dab.'),(1,4))
        self.assertEqual(m.word_errors('','music'),(1,0))
        self.assertEqual(m.word_errors('Puffco!','puffco'),(0,1))
    def test_physical_classifier(self):
        for value in ('StartSession','StartDabSpecified { temp_f: 550.0, duration_s: 100 }','SetBrightness(128)','StopSession','SelectSlot(1)'):
            self.assertTrue(m.physical(value),value)
        for value in ('OpenHud','ReadStatus(Battery)','NoWake','WakeOnly','NoAction','HandsFree(Down)'):
            self.assertFalse(m.physical(value),value)
    def test_distortion_is_bounded_and_repeatable(self):
        source=array.array('h',[32767,-32768]*100)
        filtered=lowpass_compressed(source)
        self.assertEqual(filtered,lowpass_compressed(source))
        self.assertEqual(len(filtered),len(source))
        self.assertLess(max(map(abs,filtered)),32767)
        self.assertEqual(lowpass_compressed(array.array('h',[0]*100)),array.array('h',[0]*100))
    def test_candidate_cannot_omit_a_case_or_variant(self):
        model=dict(model_sha256='a'*64,runtime_sha256='b'*64,backend='cpu',hardware='fixture',threads=4,decoding='test')
        normal=[dict(id=c['id'],variant='normal',wav_sha256='c'*64,transcript=c['reference'],wall_ms=10) for c in m.corpus()]
        with self.assertRaisesRegex(ValueError,'omitted corpus'): m.score(Path('unused'),{**model,'results':normal[:-1]})
        with self.assertRaisesRegex(ValueError,'omitted case/variant'): m.score(Path('unused'),{**model,'results':normal+[{**normal[0],'variant':'fast'}]})
        with self.assertRaisesRegex(ValueError,'duplicate'): m.score(Path('unused'),{**model,'results':normal+[normal[0]]})
        with patch.object(m,'adapter_run',return_value=[(1,c['expected']) for c in m.corpus()]),patch.object(m,'sha',return_value='d'*64):
            result=m.score(Path('unused'),{**model,'results':normal})
        self.assertEqual(result['metrics']['exact'],len(normal))
        self.assertEqual(result['metrics']['wall_ms_p95'],10)
    def test_percentiles_and_negative_matching(self):
        self.assertEqual(m.percentile([1,2,3,4,5],.95),5)
        self.assertEqual(m.percentile([1,2,3,4,5],.5),3)
        self.assertTrue(m.match('NoAction','NoWake'))
        self.assertFalse(m.match('NoWake','WakeOnly'))

if __name__=='__main__': unittest.main()
