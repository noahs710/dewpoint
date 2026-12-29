import json
from pathlib import Path
from tempfile import TemporaryDirectory
from collections import Counter
import unittest
from unittest.mock import patch
from io import StringIO
import cargo_ci_log as log

class Tests(unittest.TestCase):
    def test_only_vendor_warning_is_compacted(self):
        with TemporaryDirectory() as t:
            root=Path(t); vendor=root/'sdk'; vendor.mkdir(); vendor=vendor.resolve(); counts=Counter()
            def record(package, level, text):
                return json.dumps({'reason':'compiler-message','package_id':'path+'+package.as_uri()+'#0.1.0','message':{'level':level,'code':{'code':'lint'},'rendered':text}})+'\n'
            self.assertEqual(log.compact_line(record(vendor/'host','warning','warning: vendor\n'),vendor,counts),'')
            self.assertEqual(counts[('host','lint')],1)
            self.assertEqual(log.compact_line(record(vendor/'host','error','error: vendor\n'),vendor,counts),'error: vendor\n')
            self.assertEqual(log.compact_line(record(root/'owned','warning','warning: owned\n'),vendor,counts),'warning: owned\n')
            self.assertEqual(log.compact_line(record(root/'sdk-not-vendor','warning','warning: similar\n'),vendor,counts),'warning: similar\n')
            self.assertEqual(log.compact_line('test result: FAILED\n',vendor,counts),'test result: FAILED\n')
            self.assertEqual(log.compact_line('{bad json\n',vendor,counts),'{bad json\n')
            self.assertEqual(log.compact_line('{"reason":"future"}\n',vendor,counts),'{"reason":"future"}\n')
            self.assertEqual(log.compact_line('{"reason":"build-finished","success":false}\n',vendor,counts),'{"reason":"build-finished","success":false}\n')

    def test_process_failure_preserves_raw_bytes_and_returns_status(self):
        with TemporaryDirectory() as t:
            root=Path(t).resolve(); vendor=root/'sdk'; vendor.mkdir()
            warning=json.dumps({'reason':'compiler-message','package_id':'path+'+(vendor/'rune-host').as_uri()+'#0.1.0','message':{'level':'warning','code':{'code':'lint'},'rendered':'vendor warning'}}).encode()+b'\n'
            error=b'error: cargo fixture failed\n'; lines=[warning,error]
            class Process:
                stdout=lines
                def wait(self): return 17
            console=StringIO(); args=['wrapper','--log',str(root/'raw.log'),'--vendor-root',str(vendor),'--','test','--locked']
            with patch('sys.argv',args), patch.object(log.subprocess,'Popen',return_value=Process()) as spawn, patch('sys.stdout',console):
                self.assertEqual(log.main(),17)
                self.assertEqual(spawn.call_args.args[0],['cargo','test','--message-format=json','--locked'])
            self.assertEqual((root/'raw.log').read_bytes(),b''.join(lines))
            self.assertIn('error: cargo fixture failed',console.getvalue())
            self.assertIn('1 compacted (not fixed)',console.getvalue())
            self.assertNotIn('vendor warning',console.getvalue())

    def test_rustc_invocation_forwards_compiler_arguments(self):
        with TemporaryDirectory() as t:
            root=Path(t).resolve(); vendor=root/'sdk'; vendor.mkdir()
            class Process:
                stdout=[]
                def wait(self): return 0
            console=StringIO()
            args=['wrapper','--log',str(root/'raw.log'),'--vendor-root',str(vendor),'--','rustc','--locked','--bin','app','--','-C','codegen-units=16']
            with patch('sys.argv',args), patch.object(log.subprocess,'Popen',return_value=Process()) as spawn, patch('sys.stdout',console):
                self.assertEqual(log.main(),0)
                self.assertEqual(spawn.call_args.args[0],['cargo','rustc','--message-format=json','--locked','--bin','app','--','-C','codegen-units=16'])

if __name__=='__main__': unittest.main()


