import json
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import unittest
import urllib.error
import urllib.request

from model import fresh

ROOT = Path(__file__).parent


class ServerTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.data = Path(self.temp.name)
        self.start()

    def start(self):
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0))
            self.port = sock.getsockname()[1]
        self.url = f'http://127.0.0.1:{self.port}'
        self.process = subprocess.Popen([sys.executable, str(getattr(self, 'app', ROOT) / 'board_server.py'),
                                         '--port', str(self.port), '--data', str(self.data)],
                                        stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        for _ in range(200):
            try:
                self.request('/status')
                return
            except OSError:
                if self.process.poll() is not None:
                    self.fail(self.process.stderr.read().decode())
                time.sleep(.01)
        self.fail('server did not start')

    def stop(self):
        self.process.terminate()
        self.process.wait(timeout=10)
        errors = self.process.stderr.read().decode()
        self.process.stderr.close()
        self.assertEqual(errors, '')

    def tearDown(self):
        if self.process.poll() is None:
            self.stop()
        self.temp.cleanup()

    def request(self, path, body=None):
        req = urllib.request.Request(self.url + path,
                                     data=None if body is None else json.dumps(body).encode(),
                                     headers={'Content-Type': 'application/json'})
        with urllib.request.urlopen(req, timeout=5) as response:
            return json.load(response)

    def command(self, body):
        return self.request('/commands', body)

    def bad(self, path, body, message):
        with self.assertRaises(urllib.error.HTTPError) as caught:
            self.request(path, body)
        self.assertEqual(caught.exception.code, 400)
        self.assertIn(message, json.load(caught.exception)['error'])
        caught.exception.close()

    def dot(self, i='a', **fields):
        self.command({'op': 'create', 'object': {'id': i, 'type': 'dot', **fields}})

    def test_marks_crud_atomicity_and_restart(self):
        self.dot(x=10, y=20)
        marks = [self.request('/marks', {'x': n, 'y': n, 'target': 'a'})['mark'] for n in range(3)]
        ids = [m['id'] for m in marks]
        self.request('/marks', {'delete': ids[1]})
        new = self.request('/marks', {'x': 4, 'y': 5})['mark']
        self.assertEqual(new['n'], 4)
        moved = self.request('/marks', {'move': {'id': ids[0], 'x': 30, 'y': 50,
                                                'target': 'a', 'offset': [20, 30]}})['mark']
        self.assertEqual(moved['offset'], [20, 30])
        self.request('/marks', {'update': {'id': ids[0]}, 'note': 'edited'})
        self.command({'op': 'mark', 'id': ids[2], 'note': 'agent'})
        before = self.request('/marks?all=1')['marks']
        self.bad('/commands', [{'op': 'mark', 'add': {'x': 9, 'y': 9}}, {'op': 'bad'}], 'unknown op')
        self.assertEqual(self.request('/marks?all=1')['marks'], before)
        self.assertEqual(len(self.request('/marks')['marks']), 3)
        self.assertEqual(self.request('/marks?take=0')['marks'], [])
        self.assertEqual(len(self.request('/marks?all=1')['marks']), 3)
        self.stop(); self.start()
        self.assertEqual(self.request('/marks?all=1')['marks'], [{**m, 'read': True} for m in before])
        self.command({'op': 'mark', 'clear': True})
        self.command({'op': 'mark', 'add': {'x': 1, 'y': 2, 'note': 'new'}})
        self.assertGreater(int(self.request('/marks?take=0')['marks'][0]['id'][1:]), int(new['id'][1:]))
        self.bad('/marks', {'delete': 'm9999'}, 'unknown mark')

    def test_set_state_and_move_patch(self):
        self.dot()
        self.command({'op': 'create', 'object': {'id': 's', 'type': 'set', 'members': ['a']}})
        self.assertEqual(self.request('/state')['objects']['a']['set'], 's')
        self.command({'op': 'move', 'select': 's', 'by': [10, 20]})
        self.assertEqual(self.request('/state')['objects']['a']['x'], 10)
        persisted = json.loads((self.data / 'scene.json').read_text())
        self.assertNotIn('set', persisted['scene']['objects']['a'])

    def test_library_roundtrip_preview_atomicity_and_import(self):
        self.dot(x=10,y=20)
        self.dot('outside',x=1000,y=1000)
        self.command({'op':'create','object':{'id':'s','type':'set','members':['a'],'title':'Ideas','color':'cyan'}})
        self.command({'op':'link','id':'dangling','from':'a','to':'outside'})
        seq=self.request('/status')['seq']
        self.request('/ack',{'client':'test','stage':'checkpoint','seq':seq,'visible':True,
                             'boxes':{'s':{'x':0,'y':0,'w':100,'h':100},'a':{'x':10,'y':20,'w':16,'h':16}}})
        result=self.command({'op':'library','save':'s'})
        i=result['library']['id']
        summary=self.request('/library')['entries'][0]
        self.assertEqual((summary['title'],summary['count'],summary['setCount']),('Ideas',2,1))
        with urllib.request.urlopen(self.url+'/library/'+i) as response:
            self.assertIn('Ideas.vwset.json',response.headers['Content-Disposition'])
            entry=json.load(response)
        self.assertEqual(set(entry['objects']),{'a','s'})
        self.assertNotIn('box',entry['objects']['a'])
        with urllib.request.urlopen(self.url+'/library/'+i+'/preview.svg') as response:
            self.assertEqual(response.headers.get_content_type(),'image/svg+xml')
            self.assertIn("default-src 'none'",response.headers['Content-Security-Policy'])
            self.assertIn('<rect',response.read().decode())
        inserted=self.command({'op':'library','insert':i,'at':[200,300]})['inserted']
        self.assertEqual(inserted,['s-2'])
        self.assertEqual(self.request('/state')['objects']['a-2']['x'],160)
        self.command({'op':'library','rename':i,'title':'Renamed'})
        self.assertEqual(self.request('/library')['entries'][0]['title'],'Renamed')
        before=self.request('/library')
        self.bad('/commands',[{'op':'library','delete':i},{'op':'bad'}],'unknown op')
        self.assertEqual(self.request('/library'),before)
        self.command({'op':'library','delete':i})
        self.assertEqual(self.request('/library')['entries'],[])
        imported=self.command({'op':'library','import':entry})['library']['id']
        self.command({'op':'clear'})
        self.command({'op':'library','insert':imported})
        self.assertEqual(set(self.request('/state')['objects']),{'a','s'})
        log=(self.data/'history.jsonl').read_text()
        self.assertIn('<elided 2 objects>',log)
        self.assertNotIn('\"format\": \"vwset\"',log)
        board=self.command({'op':'library','save':'board'})['library']['id']
        self.assertEqual(self.request('/library/'+board)['root'],None)
        self.bad('/commands',{'op':'library','insert':'../scene'},'invalid library id')

    def test_undo_redo_restart_and_legacy_history_migration(self):
        self.dot()
        self.command({'op':'move','select':'a','by':[10,20]})
        self.command({'op':'undo'})
        self.assertEqual(self.request('/state')['objects']['a']['x'],0)
        self.command({'op':'redo'})
        self.assertEqual(self.request('/state')['objects']['a']['x'],10)
        before=self.request('/state')['objects']
        self.bad('/commands',[{'op':'undo'},{'op':'move','select':'a','by':[99,0]},{'op':'bad'}],'unknown op')
        self.assertEqual(self.request('/state')['objects'],before)
        self.command({'op':'undo'})
        self.assertEqual(self.request('/state')['objects']['a']['x'],0)
        self.stop()
        persisted=json.loads((self.data/'scene.json').read_text())
        self.assertEqual(set(persisted),{'scene','seq','marks','mark_seq'})
        self.assertTrue((self.data/'undo.json').exists())
        self.start();self.command({'op':'redo'})
        self.assertEqual(self.request('/state')['objects']['a']['x'],10)
        self.stop()
        legacy={'scene':fresh(),'seq':10,'undo':[persisted['scene']],'redo':[],
                'marks':[{'n':1,'batch':1,'x':1,'y':2,'target':None,'note':'legacy','read':False}]}
        (self.data/'scene.json').write_text(json.dumps(legacy))
        (self.data/'undo.json').unlink()
        (self.data/'history.jsonl').write_text('preserved\\n')
        (self.data/'scene.v2.json').write_text('preserved')
        self.start()
        self.assertTrue((self.data/'undo.json').exists())
        self.assertEqual(self.request('/marks?all=1')['marks'][0]['id'],'m1')
        self.command({'op':'undo'})
        self.assertEqual(self.request('/state')['objects']['a']['x'],0)
        self.assertTrue((self.data/'history.jsonl').read_text().startswith('preserved\\n'))
        self.assertEqual((self.data/'scene.v2.json').read_text(),'preserved')

    def test_large_library_import_and_fixed_anchor_bounds(self):
        entry={'format':'vwset','version':1,'title':'Large','kind':'board','root':None,
               'objects':{str(n):{'id':str(n),'type':'text','text':'x'*18000} for n in range(150)},
               'presets':{},'bounds':{'x':0,'y':0,'w':100,'h':100},'preview':''}
        i=self.command({'op':'library','import':entry})['library']['id']
        self.assertEqual(self.request('/library/'+i)['objects']['149']['text'],'x'*18000)
        self.bad('/commands',{'op':'wait','unused':'x'*2_100_000},'2MB')
        self.command({'op':'create','object':{'id':'e','type':'edge','from':[100,200],'to':[300,500]}})
        i=self.command({'op':'library','save':'board'})['library']['id']
        self.assertEqual(self.request('/library/'+i)['bounds'],{'x':100,'y':200,'w':200,'h':300})
        self.assertIn('<line',self.request('/library/'+i)['preview'])

    def cli(self,*args):
        run=subprocess.run([sys.executable,str(ROOT/'boardctl.py'),'--port',str(self.port),*args],
                           capture_output=True,text=True,timeout=5)
        self.assertEqual(run.returncode,0,run.stderr)
        return run.stdout

    def test_boardctl_library_and_mark_laser_actions(self):
        self.dot()
        self.command({'op':'mark','add':{'x':1,'y':2}})
        self.cli('marks')
        self.assertEqual(len(json.loads(self.cli('marks','--all'))['marks']),1)
        self.assertEqual(json.loads(self.cli('laser')),{'visible':False})
        i=json.loads(self.cli('library','save','board','--title','CLI'))['library']['id']
        self.assertEqual(json.loads(self.cli('library'))['entries'][0]['id'],i)
        out=self.data/'export.vwset.json'
        self.cli('library','export',i,'--out',str(out))
        self.assertEqual(json.loads(self.cli('library','export',i))['title'],'CLI')
        self.cli('library','import',str(out))
        inserted=json.loads(self.cli('library','insert',i,'--at','100,200'))['inserted']
        self.assertEqual(inserted,['a-2'])
        self.assertEqual(self.request('/state')['objects']['a-2']['x'],92)
        self.assertEqual(json.loads(self.cli('library','{\"save\":\"board\",\"title\":\"JSON\"}'))['library']['title'],'JSON')

    def test_static_ui_routes_isolated_from_browser_worktree(self):
        self.stop()
        self.app=self.data/'app';self.app.mkdir()
        for name in ('board_server.py','model.py','presets.json'):
            shutil.copy2(ROOT/name,self.app/name)
        self.start()
        self.assertEqual(self.request('/ui/tools.json'),[])
        tools=self.app/'ui'/'tools';tools.mkdir(parents=True)
        (tools/'z.js').write_text('export const z=1;')
        (tools/'a.js').write_text('export const a=2;')
        (self.app/'ui'/'theme.css').write_text('body{}')
        (self.app/'ui'/'icon.svg').write_text('<svg/>')
        self.assertEqual(self.request('/ui/tools.json'),['a.js','z.js'])
        for path,mime,expected in [('/ui/tools/a.js','application/javascript','export const a=2;'),
                                   ('/ui/theme.css','text/css','body{}'),('/ui/icon.svg','image/svg+xml','<svg/>')]:
            with urllib.request.urlopen(self.url+path) as response:
                self.assertEqual(response.headers.get_content_type(),mime)
                self.assertEqual(response.headers['Cache-Control'],'no-store')
                self.assertEqual(response.read().decode(),expected)
        for path in ('/ui/../model.py','/ui/../model.js','/ui/tools/missing.js'):
            with self.assertRaises(urllib.error.HTTPError) as caught:urllib.request.urlopen(self.url+path)
            self.assertEqual(caught.exception.code,404);caught.exception.close()
        self.assertEqual(self.request('/status')['features'],['sets','marks','laser','library'])

    def test_sse_snapshot_side_events_and_mapped_move_fields(self):
        self.dot()
        self.command({'op':'create','object':{'id':'s','type':'set','members':['a']}})
        stream=urllib.request.urlopen(self.url+'/events',timeout=5)
        def event():
            name='message';data=None
            while True:
                line=stream.readline().decode().strip()
                if not line:
                    if data is not None:return name,json.loads(data)
                    continue
                if line.startswith('event: '):name=line[7:]
                if line.startswith('data: '):data=line[6:]
        try:
            name,snapshot=event()
            self.assertEqual(name,'snapshot')
            self.assertIn('laser',snapshot);self.assertEqual(snapshot['library'],[])
            self.command({'op':'move','to':{'a':[0,0]}})
            _,move=event()
            self.assertIn('a',[o['id'] for o in move['patch']['upsert']])
            self.assertTrue({'x','y'}<=set(move['patch']['fields']['a']))
            self.command({'op':'mark','add':{'x':1,'y':2}})
            _,mark=event();self.assertEqual(mark['op'],'mark');self.assertEqual(mark['patch']['upsert'],[])
            name,marks=event();self.assertEqual(name,'marks');self.assertEqual(marks[0]['id'],'m1')
            self.request('/laser',{'x':1,'y':2,'held':True})
            name,laser=event();self.assertEqual(name,'laser');self.assertTrue(laser['held'])
            self.command({'op':'library','save':'board'})
            _,library=event();self.assertEqual(library['op'],'library')
            name,entries=event();self.assertEqual(name,'library');self.assertEqual(entries[0]['count'],2)
        finally:stream.close()

    def test_laser_trail_containment_atomicity_and_release_persistence(self):
        self.assertEqual(self.request('/laser'), {'visible':False})
        self.command({'op':'create','items':[{'id':'s','type':'set'}, {'id':'small','type':'set','set':'s'}]})
        seq=self.request('/status')['seq']
        self.request('/ack',{'client':'test','stage':'checkpoint','seq':seq,'visible':True,
                             'boxes':{'s':{'x':0,'y':0,'w':100,'h':100},
                                      'small':{'x':10,'y':10,'w':20,'h':20}}})
        for n in range(50):
            state=self.request('/laser',{'client':'test','x':15,'y':15,'held':True,'target':'missing'})
        self.assertEqual(len(state['trail']),48)
        self.assertEqual(state['set'],'small')
        self.assertIsNone(state['target'])
        self.assertFalse((self.data/'laser.json').exists())
        released=self.request('/laser',{'x':15,'y':15,'held':False})
        self.assertTrue(released['visible']);self.assertFalse(released['held'])
        self.assertEqual(json.loads((self.data/'laser.json').read_text()),released)
        self.bad('/commands',[{'op':'laser','at':[90,90]},{'op':'bad'}],'unknown op')
        self.assertEqual(self.request('/laser'),released)
        self.stop();self.start()
        self.assertEqual(self.request('/laser'),released)
        state=self.request('/laser',{'x':2,'y':3,'held':True})
        self.assertEqual(len(state['trail']),1)
        self.assertEqual(json.loads((self.data/'laser.json').read_text()),released)
        self.command({'op':'laser','at':[4,5],'color':'cyan'})
        self.assertEqual(self.request('/state')['laser']['x'],4)
        self.command({'op':'laser','clear':True})
        self.assertFalse(self.request('/laser')['visible'])
        self.assertEqual(self.request('/laser')['trail'],[])



if __name__ == '__main__':
    unittest.main()
