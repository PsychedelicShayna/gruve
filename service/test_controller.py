import contextlib
import asyncio
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
from . import controller as controller_module
from .controller import Controller
from .pipeline import Home
from ..core.engines import ENGINE_ORDER
from ..core.process import birth
from ..hear import stuck

ENGINE = '''import json,socket,sys,time,pathlib,os,threading
s=socket.socket(socket.AF_UNIX);s.connect(sys.argv[1])
active=False
count=0
root=pathlib.Path(sys.argv[2]).parent
def note(cmd):
 if (root/'log-commands').exists():
  with (root/'commands').open('a') as handle: handle.write(cmd+'\\n')
def finish(request=None):
 global active,count
 active=False
 status={'state':'transcribing'}
 if request is None:status['type']='status'
 else:status['id']=request['id']
 print(json.dumps(status),flush=True)
 while not pathlib.Path(sys.argv[2]).exists():time.sleep(.005)
 count+=1
 s.sendall((json.dumps({'text':'delivered','label':'speech','start_ms':0,'end_ms':10})+'\\n').encode())
 if (root/'bad-count').exists():count=-1
 if (root/'fail-mode').exists():
  count+=3
  print(json.dumps({'type':'completion','state':'error','error':'broke','emitted_segments':count}),flush=True)
  time.sleep(.1)
  for _ in range(3):s.sendall((json.dumps({'text':'failed','label':'speech','start_ms':0,'end_ms':10})+'\\n').encode())
  return
 done={'type':'completion','state':'idle','emitted_segments':count}
 if (root/'warn-mode').exists():done['warning']='uncut'
 print(json.dumps(done),flush=True)
print(json.dumps({'state':'idle'}),flush=True)
for line in sys.stdin:
 r=json.loads(line);cmd=r['command'];note(cmd)
 if cmd=='start':
  if (root/'mute-start').exists():continue
  active=True;result={'state':'recording'}
  if (root/'orphan-mode').exists():
   import subprocess
   recorder=subprocess.Popen([sys.executable,'-c','import time;time.sleep(60)'],stdin=subprocess.DEVNULL,stdout=subprocess.DEVNULL)
   (root/'recorder').write_text(str(recorder.pid))
   print(json.dumps({'id':r['id'],**result}),flush=True)
   os._exit(9)
  if (root/'cap-mode').exists():
   print(json.dumps({'id':r['id'],**result}),flush=True)
   finish()
   continue
  if (root/'preack-mode').exists():
   (root/'fixture-capture').write_text('1')
   os.write(1, b'malformed recording acknowledgement\\n')
   continue
  if (root/'burst-mode').exists():
   os.write(1, (json.dumps({'id':r['id'],'state':'recording'})+'\\n'+json.dumps({'state':'error','error':'burst'})+'\\n').encode())
   continue
  if (root/'bad-stop-mode').exists():
   (root/'fixture-capture').write_text('1')
   os.write(1, (json.dumps({'id':r['id'],'state':'recording'})+'\\n'+json.dumps({'state':'error','error':'bad-stop'})+'\\n').encode())
   continue
  if (root/'recover-mode').exists():
   print(json.dumps({'id':r['id'],'state':'recording'}),flush=True)
   print(json.dumps({'state':'error','error':'recover broke'}),flush=True)
   continue
  if (root/'error-mode').exists():
   print(json.dumps({'id':r['id'],**result}),flush=True)
   print(json.dumps({'state':'error','error':'capture broke'}),flush=True)
   continue
 elif cmd=='stop':
  if (root/'bad-stop-mode').exists():
   os.write(1, b'[]\\n')
   continue
  if (root/'hold-stop').exists():
   ident=r['id']
   def ack_later(ident=ident):
    while not (root/'release-stop').exists(): time.sleep(.005)
    print(json.dumps({'id':ident,'state':'idle'}),flush=True)
   threading.Thread(target=ack_later,daemon=True).start()
   (root/'saw-stop').write_text('1')
   continue
  if (root/'preack-mode').exists():
   (root/'fixture-capture').unlink(missing_ok=True)
   (root/'saw-stop').write_text('1')
   result={'state':'idle'}
  elif (root/'recover-mode').exists():
   print(json.dumps({'id':r['id'],'state':'transcribing'}),flush=True)
   s.sendall((json.dumps({'text':'fixture transcript','label':'speech','start_ms':0,'end_ms':10})+'\\n').encode())
   print(json.dumps({'type':'completion','state':'idle','emitted_segments':1}),flush=True)
   continue
  elif (root/'error-mode').exists():
   active=False
   (root/'saw-stop').write_text('1')
   result={'state':'idle'}
  elif not active:result={'state':'idle','emitted_segments':count}
  elif (root/'race-mode').exists():
   finish()
   while not (root/'release-ack').exists():time.sleep(.005)
   result={'state':'idle','emitted_segments':count}
  else:
   finish(r)
   continue
 elif cmd=='shutdown':result={'state':'stopped'}
 result['id']=r['id'];print(json.dumps(result),flush=True)
 if cmd=='shutdown':break
'''

LISTENER_ENGINE = r'''import json, os, pathlib, signal, socket, sys, time
root = pathlib.Path(sys.argv[2])
sock = socket.socket(socket.AF_UNIX)
def phrase(text):
    sock.sendall((json.dumps(dict(label='speech', text=text, start_ms=0, end_ms=100))+'\n').encode())
def stop(*_):
    if (root/'bad-stream').exists():
        phrase(None)
    else:
        if (root/'slow-flush').exists():
            time.sleep(.5)
        if (root/'recorder-mode').exists():
            recorder.kill()  # The recording has ended; the backlog has not.
            recorder.wait()
        if (root/'backlog').exists():
            for word in ('b', 'c'):  # Works, but is silent longer than the limit.
                end = time.monotonic() + 1.2
                while time.monotonic() < end:
                    pass
                phrase(word)
        if (root/'stuck').exists():
            (root/'is-stuck').touch()
            time.sleep(60)
        if (root/'spin').exists():
            while True:
                pass
        phrase(' two ')
    if (root/'bad-tail').exists():
        phrase(None)
    if (root/'slow-group').exists():
        import subprocess  # Holds up the closing of the process group.
        subprocess.Popen([sys.executable, '-c', 'import signal,time,pathlib;signal.signal(15,signal.SIG_IGN);pathlib.Path(%r).touch();time.sleep(3)' % str(root/'grouped')])
        while not (root/'grouped').exists():
            time.sleep(.005)
    if (root/'bad-exit').exists():
        os._exit(7)
    sock.close()
    if (root/'linger').exists():
        signal.signal(signal.SIGTERM, signal.SIG_DFL)
        time.sleep(60)
    sys.exit(0)
signal.signal(signal.SIGTERM, stop)
if (root/'recorder-mode').exists():
    import subprocess
    late = ['/bin/sh', '-c', 'sleep .1; exec "$0"'] if (root/'late-recorder').exists() else []
    recorder = subprocess.Popen([*late, str(root/'arecord')])
if (root/'loading').exists():
    (root/'is-loading').touch()
    time.sleep(60)
sock.connect(sys.argv[1])
phrase(' one ')
while not (root/'crash').exists():
    if (root/'lose-microphone').exists():
        # As the real listener: the recorder is gone, then the open phrase is flushed.
        recorder.kill()
        recorder.wait()
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        phrase(' two ')
        time.sleep(.3)
        sys.exit(0)
    time.sleep(.005)
if (root/'final-before-crash').exists():
    phrase(' last ')
if (root/'slow-close').exists():
    time.sleep(.6)
os._exit(7)
'''


class DeliveryTest(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        engine = self.root/'engine.py'
        engine.write_text(ENGINE)
        self.home = Home(self.root/'home')
        self.home.ensure()
        for name, code in (('safe', 'ok'), ('failure', 'fail')):
            method = self.home.inputs/name
            method.write_text(f'#!{sys.executable}\nimport pathlib,sys,time\nwhile not pathlib.Path({str(self.root/"destination-release")!r}).exists():time.sleep(.005)\ntext=sys.stdin.read()\nif {code!r}=="fail":sys.exit(7)\nwith pathlib.Path({str(self.root/"output")!r}).open("a") as out:out.write(text)\n')
            method.chmod(0o755)
        self.home.select_input('safe')
        self.config = {'engines': {'fixture': {'protocol': 'jsonl', 'argv': [sys.executable, str(engine), '{socket}', str(self.root/'upstream-release')], 'command_timeout': 3}}}
        self.controller = Controller(self.config, self.root/'run', self.root/'state', self.home.root)
        self.serving = asyncio.create_task(self.controller.serve())
        async with asyncio.timeout(3):
            while not (self.root/'run/control.sock').exists():
                await asyncio.sleep(.01)
        reader, self.subscriber = await asyncio.open_unix_connection(str(self.root/'run/control.sock'))
        self.subscriber.write(b'{"command":"subscribe"}\n')
        await self.subscriber.drain()
        self.events = []

        async def collect():
            while line := await reader.readline():
                self.events.append(json.loads(line))
        self.collecting = asyncio.create_task(collect())
        await self.call('engine', name='fixture')
        # Let the selection snapshots arrive so tests that clear events see only their own.
        async with asyncio.timeout(3):
            while not any(event['engine'] == 'fixture' for event in self.events):
                await asyncio.sleep(.005)
        await asyncio.sleep(.05)

    async def call(self, command, **fields):
        reader, writer = await asyncio.open_unix_connection(str(self.root/'run/control.sock'))
        try:
            writer.write((json.dumps({'command': command, **fields})+'\n').encode())
            await writer.drain()
            async with asyncio.timeout(5):
                result = json.loads(await reader.readline())
            if not result['ok']:
                raise RuntimeError(result['error'])
            return result['result']
        finally:
            writer.close()
            await writer.wait_closed()

    async def observed(self, state):
        async with asyncio.timeout(3):
            while not any(event['state'] == state for event in self.events):
                await asyncio.sleep(.005)

    async def asyncTearDown(self):
        self.controller.shutdown.set()
        await asyncio.wait_for(self.serving, 5)
        self.subscriber.close()
        await self.subscriber.wait_closed()
        await asyncio.wait_for(self.collecting, 3)
        self.temp.cleanup()

    async def test_cycle_order_wrap_and_unknown_current(self):
        expected = [
            'assemblyai', 'soniox', 'openai/gpt-transcribe', 'openai/gpt-4o-mini-transcribe',
            'openai/gpt-4o-transcribe', 'openai/whisper-1', 'parakeet', 'parakeet-classic',
            'local/nemotron-streaming-en-0.6b', 'local/parakeet-tdt-0.6b-v3', 'local/whisper-base',
            'local/whisper-large-v3-turbo', 'local/whisper-small', 'xai',
            'assemblyai/universal-2', 'assemblyai/universal-3-pro', 'assemblyai/universal-3-5-pro',
            'soniox/stt-async-v5', 'openai/gpt-4o-transcribe-diarize', *ENGINE_ORDER[19:], 'extra', 'fixture']
        self.config['engines']['extra'] = self.config['engines']['fixture']
        self.config['engines']['soniox'] = self.config['engines']['fixture']
        self.assertEqual(await self.call('engines'), {'engine': 'fixture', 'engines': expected})
        for name in expected:
            self.assertEqual((await self.call('engine-cycle', step=1))['engine'], name)
        await self.call('engine', name='assemblyai')
        self.assertEqual((await self.call('engine-cycle', step=-1))['engine'], 'fixture')
        for step, name in ((1, 'assemblyai'), (-1, 'fixture')):
            self.controller.state['engine'] = 'removed'
            self.assertEqual((await self.call('engine-cycle', step=step))['engine'], name)
        for step in (True, False, 0, 2, -2, 1.0, '1', None):
            with self.assertRaisesRegex(RuntimeError, 'step'):
                await self.call('engine-cycle', step=step)
        self.assertEqual(self.controller.state['engine'], 'fixture')

    async def test_busy_selection_rejected_without_waiting_for_lock(self):
        async with self.controller.lock:
            self.assertEqual((await self.call('engines'))['engine'], 'fixture')
            with self.assertRaisesRegex(RuntimeError, 'busy'):
                await self.call('engine-cycle', step=1)
            with self.assertRaisesRegex(RuntimeError, 'busy'):
                await self.call('engine', name='soniox')
        await self.call('start')
        with self.assertRaisesRegex(RuntimeError, 'busy'):
            await self.call('engine-cycle', step=-1)
        await self.call('stop')
        (self.root/'upstream-release').touch()
        await self.observed('delivering')
        with self.assertRaisesRegex(RuntimeError, 'busy'):
            await self.call('engine', name='soniox')
        (self.root/'destination-release').touch()
        await self.controller.completion_task
        self.assertEqual((await self.call('status'))['engine'], 'fixture')

    async def test_failed_selection_never_advertises_candidate(self):
        (self.root/'upstream-release').touch()
        (self.root/'destination-release').touch()
        await self.call('start')
        await self.call('stop')
        await self.controller.completion_task
        proc = self.controller.proc
        self.config['engines']['invalid'] = {'protocol': 'jsonl', 'argv': []}
        with self.assertRaisesRegex(RuntimeError, 'nonempty array'):
            await self.call('engine', name='invalid')
        self.assertIs(self.controller.proc, proc)
        self.events.clear()
        with patch('gruve.service.controller.save', side_effect=OSError('disk full')), self.assertRaisesRegex(RuntimeError, 'disk full'):
            await self.call('engine', name='soniox')
        self.assertIsNotNone(proc.returncode)
        self.assertEqual((await self.call('status'))['engine'], 'fixture')
        self.assertEqual(json.loads((self.root/'state').read_text()), {'engine': 'fixture'})
        await self.call('usage', usage={'barrier': True})
        async with asyncio.timeout(3):
            while not any(e.get('usage') == {'barrier': True} for e in self.events):
                await asyncio.sleep(.005)
        self.assertTrue(all(e['engine'] == 'fixture' for e in self.events))

    async def test_switch_from_settled_delivery_error_clears_shutdown_failure(self):
        self.home.select_input('failure')
        (self.root/'upstream-release').touch()
        (self.root/'destination-release').touch()
        await self.call('start')
        await self.call('stop')
        await self.controller.completion_task
        self.assertEqual(self.controller.state['state'], 'error')
        result = await self.call('engine-cycle', step=1)
        self.assertEqual(result['engine'], 'assemblyai')
        self.assertEqual((result['state'], result['pipeline'], result['error']), ('idle', 'idle', None))
        self.assertIsNone(self.controller.completion_task)
        self.assertIsNone(self.controller.stop_ack_task)
        await self.call('shutdown')

    async def test_listener_preconnection_exit_allows_switching_away(self):
        self.config['engines']['parakeet'] = {
            'protocol': 'process', 'argv': [sys.executable, '-c', 'raise SystemExit(7)']}
        await self.call('engine', name='parakeet')
        with self.assertRaisesRegex(RuntimeError, 'exited 7'):
            await self.call('start')
        self.assertEqual((await self.call('status'))['state'], 'error')
        self.assertEqual((await self.call('engine', name='soniox'))['state'], 'idle')

    async def test_listener_exits_immediately_after_first_phrase(self):
        (self.root/'crash').touch()
        await self.start_listener('parakeet')
        await self.observed('error')
        self.assertEqual((self.root/'last-transcript.txt').read_text(), 'one')
        self.assertFalse((self.root/'output').exists())

    async def start_listener(self, name):
        engine = self.root/'listener.py'
        engine.write_text(LISTENER_ENGINE)
        self.config['engines']['parakeet'] = {
            'protocol': 'process', 'connect_timeout': 3,
            'argv': [sys.executable, str(engine), '{socket}', str(self.root)]}
        await self.call('engine', name=name)
        self.events.clear()
        await self.call('start')
        async with asyncio.timeout(3):
            while not self.controller.received_segments:
                await asyncio.sleep(.005)

    async def test_listener_buffers_until_final_flush(self):
        (self.root/'destination-release').touch()
        await self.start_listener('parakeet')
        await self.controller.queue.join()
        self.assertFalse((self.root/'output').exists())
        await self.call('stop')
        await self.controller.completion_task
        self.assertEqual((self.root/'output').read_text(), 'one two')
        self.assertEqual(self.controller.received_segments, 2)
        self.assertIsNone(self.controller.listener)

    async def test_listener_live_delivers_before_stop_and_does_not_replay(self):
        (self.root/'destination-release').touch()
        await self.start_listener('parakeet-classic')
        await self.controller.queue.join()
        self.assertEqual((self.root/'output').read_text(), 'one')
        await self.call('stop')
        await self.controller.completion_task
        self.assertEqual((self.root/'output').read_text(), 'onetwo')
        self.assertEqual(self.controller.received_segments, 2)

    async def test_listener_crash_keeps_text_without_carryover(self):
        (self.root/'destination-release').touch()
        await self.start_listener('parakeet')
        (self.root/'final-before-crash').touch()
        (self.root/'crash').touch()
        await self.observed('error')
        self.assertFalse(self.controller.capture_active)
        self.assertIsNone(self.controller.listener)
        self.assertEqual((self.root/'last-transcript.txt').read_text(), 'one last')
        self.assertFalse((self.root/'output').exists())
        (self.root/'crash').unlink()
        await self.call('start')
        async with asyncio.timeout(3):
            while not self.controller.received_segments:
                await asyncio.sleep(.005)
        await self.call('stop')
        await self.controller.completion_task
        self.assertEqual((self.root/'output').read_text(), 'one two')

    async def test_listener_bad_final_record_keeps_only_validated_text(self):
        await self.start_listener('parakeet')
        (self.root/'bad-stream').touch()
        with self.assertRaisesRegex(RuntimeError, 'speech text'):
            await self.call('stop')
        self.assertEqual((self.root/'last-transcript.txt').read_text(), 'one')
        self.assertFalse((self.root/'output').exists())
        self.assertIsNone(self.controller.listener)

    async def test_listener_shutdown_deadline_keeps_flushed_text(self):
        await self.start_listener('parakeet')
        (self.root/'linger').touch()
        with self.assertRaisesRegex(RuntimeError, 'drain timed out'):
            await self.call('shutdown', timeout=.5)
        self.assertEqual((self.root/'last-transcript.txt').read_text(), 'one two')
        self.assertFalse((self.root/'output').exists())

    async def test_failed_backup_does_not_block_delivery(self):
        (self.root/'destination-release').touch()
        await self.start_listener('parakeet')
        with patch.object(self.controller, 'keep_transcript', side_effect=OSError('disk full')):
            await self.call('stop')
            await self.controller.completion_task
        self.assertEqual((self.root/'output').read_text(), 'one two')
        self.assertIn('disk full', self.controller.state['error'])

    async def test_rejected_shutdown_leaves_the_recording_running(self):
        await self.call('start')
        with self.assertRaisesRegex(RuntimeError, 'positive'):
            await self.call('shutdown', timeout=-1)
        self.assertEqual((await self.call('status'))['state'], 'recording')

    async def test_shutdown_deadline_waits_for_the_final_flush(self):
        await self.start_listener('parakeet')
        (self.root/'slow-flush').touch()
        with self.assertRaisesRegex(RuntimeError, 'drain timed out'):
            await self.call('shutdown', timeout=.1)
        self.assertEqual((self.root/'last-transcript.txt').read_text(), 'one two')

    def use_action(self):
        for release in ('upstream-release', 'destination-release'):
            (self.root/release).touch()
        action = self.home.presets/'command/90-run.action'
        action.parent.mkdir()
        action.write_text(f'#!/bin/sh\ncat >> {self.root}/ran\n')
        action.chmod(0o755)
        self.home.select_preset('command')

    async def test_action_is_not_run_when_a_stop_races_the_end_or_an_error(self):
        self.use_action()
        (self.root/'race-mode').touch()
        (self.root/'release-ack').touch()
        await self.call('start')
        await self.call('stop')
        await self.controller.completion_task
        self.assertEqual(self.controller.state['state'], 'error')
        (self.root/'race-mode').unlink()
        (self.root/'recover-mode').touch()
        self.events.clear()
        await self.call('start')
        await self.observed('error')
        await self.controller.completion_task
        self.assertFalse((self.root/'ran').exists())

    async def test_action_waiting_on_a_failed_engine_does_not_block_the_next(self):
        self.use_action()
        for early in (True, False):  # Speech before or after the engine reports its error.
            (self.root/'error-mode').touch()
            self.events.clear()
            await self.call('start')
            if not early:
                await self.observed('error')
            await self.controller.accept('phrase')
            await asyncio.wait_for(self.controller.queue.join(), 3)
            self.assertFalse((self.root/'ran').exists())
        (self.root/'error-mode').unlink()
        await self.call('start')
        await self.call('stop')
        await self.controller.completion_task
        self.assertEqual((self.root/'ran').read_text(), 'delivered')

    async def test_stray_speech_does_not_block_or_spoil_the_next_recording(self):
        self.use_action()
        await self.controller.accept('stray')
        await asyncio.sleep(.05)
        await self.call('start')
        await self.call('stop')
        await self.controller.completion_task
        self.assertEqual((self.root/'ran').read_text(), 'delivered')
        self.assertEqual(self.controller.state['state'], 'idle')

    async def test_an_earlier_stop_does_not_permit_later_or_unannounced_speech(self):
        self.use_action()
        await self.call('start')
        await self.call('stop')
        await self.controller.completion_task
        await self.controller.accept('late')
        await self.controller.queue.join()
        self.assertEqual(self.controller.state['state'], 'idle')  # Not stuck in delivering.
        self.assertIn('outside a recording', self.controller.state['error'])
        self.controller._check_selection()
        await self.controller.accept('just before the start')
        await self.call('start')
        await self.call('stop')
        await self.controller.completion_task
        self.assertEqual((self.controller.state['state'], self.controller.state['error']), ('idle', None))
        self.assertEqual((self.root/'ran').read_text(), 'delivereddelivered')
        await self.call('start')
        self.controller.received_segments += 1
        await self.controller.accept('unannounced')
        await self.call('stop')
        await self.controller.completion_task
        self.assertEqual((self.root/'ran').read_text(), 'delivereddelivered')

    async def test_commands_of_a_failed_recording_never_run_in_the_next(self):
        self.use_action()
        (self.root/'fail-mode').touch()
        await self.call('start')
        await self.call('stop')
        with self.assertRaisesRegex(RuntimeError, 'busy'):
            await self.call('start')  # Its speech is still arriving.
        await self.controller.completion_task
        self.assertEqual((self.controller.state['state'], self.controller.state['error']), ('error', 'broke'))
        self.assertTrue(self.controller.queue.empty())
        self.assertEqual(self.controller.received_segments, 4)
        (self.root/'fail-mode').unlink()
        await self.call('start')
        await self.call('stop')
        await self.controller.completion_task
        self.assertEqual((self.root/'ran').read_text(), 'delivered')
        self.assertEqual(self.controller.state['state'], 'idle')

    async def test_action_is_not_run_when_the_completion_is_invalid(self):
        self.use_action()
        (self.root/'bad-count').touch()
        await self.call('start')
        await self.call('stop')
        await self.controller.completion_task
        self.assertFalse((self.root/'ran').exists())
        self.assertEqual(self.controller.state['state'], 'error')
        self.assertIsNone(self.controller.proc)  # It may still send speech.

    async def test_live_action_is_not_run_when_the_stop_fails(self):
        self.use_action()
        for failure in ('bad-exit', 'bad-tail'):
            with self.subTest(failure):
                (self.root/'ran').unlink(missing_ok=True)
                (self.root/failure).touch()
                await self.start_listener('parakeet-classic')
                await self.controller.queue.join()
                await self.call('stop')
                await self.controller.completion_task
                (self.root/failure).unlink()
                self.assertEqual((self.root/'ran').read_text(), 'one')
                self.assertEqual((self.root/'last-transcript.txt').read_text(), 'two')

    def use_recorder(self):
        recorder = self.root/'arecord'
        recorder.write_text('#!/bin/sh\nwhile :; do sleep .1; done\n')
        recorder.chmod(0o755)
        (self.root/'recorder-mode').touch()

    async def test_action_is_not_run_when_the_microphone_was_lost_just_before_the_stop(self):
        self.use_action()
        self.use_recorder()
        for name, ran in (('parakeet-classic', 'one'), ('parakeet', ''), ('parakeet-classic', 'one')):
            with self.subTest(name):
                if (self.root/'lose-microphone').exists() and name == 'parakeet-classic':
                    (self.root/'late-recorder').touch()  # Its name appears only after it connects.
                (self.root/'ran').write_text('')
                (self.root/'lose-microphone').unlink(missing_ok=True)
                await self.start_listener(name)
                await self.controller.queue.join()
                async with asyncio.timeout(1):
                    while not self.controller.listener.recorders:
                        await asyncio.sleep(.01)
                (self.root/'lose-microphone').touch()
                async with asyncio.timeout(3):
                    while self.controller.received_segments < 2:
                        await asyncio.sleep(.001)
                await self.call('stop')  # It is still unloading its models.
                await self.controller.completion_task
                self.assertEqual((self.root/'ran').read_text(), ran)
                self.assertIn('two', (self.root/'last-transcript.txt').read_text())

    async def test_live_action_needs_no_wait_while_the_recorder_runs(self):
        self.use_action()
        self.use_recorder()
        await self.start_listener('parakeet-classic')
        async with asyncio.timeout(.8):
            await self.controller.queue.join()
        self.assertEqual((self.root/'ran').read_text(), 'one')
        await self.call('stop')
        await self.controller.completion_task
        self.assertEqual((self.root/'ran').read_text(), 'onetwo')

    async def test_slow_listener_keeps_every_phrase_while_it_works(self):
        (self.root/'destination-release').touch()
        self.use_recorder()
        (self.root/'backlog').touch()
        for name, text in (('parakeet', 'one b c two'), ('parakeet-classic', 'onebctwo')):
            with self.subTest(name), patch.object(stuck, 'STALL', .8):
                (self.root/'output').write_text('')
                await self.start_listener(name)
                await self.call('stop')
                await self.controller.completion_task
                self.assertEqual((self.root/'output').read_text(), text)
                self.assertEqual((self.controller.state['state'], self.controller.state['error']), ('idle', None))
                self.assertIn('transcribing', [event['state'] for event in self.events])

    async def test_listener_that_stops_working_or_never_finishes_is_ended(self):
        (self.root/'destination-release').touch()
        self.use_recorder()
        for mode, limit, reason in (('stuck', 'STALL', 'made no progress'), ('spin', 'LIMIT', 'was still not finished')):
            with self.subTest(mode), patch.object(stuck, limit, .8):
                (self.root/mode).touch()
                await self.start_listener('parakeet')
                pid = self.controller.proc.pid
                async with asyncio.timeout(5):
                    with self.assertRaisesRegex(RuntimeError, reason):
                        await self.call('stop')
                (self.root/mode).unlink()
                self.assertFalse(Path(f'/proc/{pid}').exists())
                self.assertEqual(self.controller.state['state'], 'error')
                self.assertIn(reason, self.controller.state['error'])
                self.assertIn('the end may be missing, the text so far is in last-transcript.txt', self.controller.state['error'])
                self.assertEqual((self.root/'last-transcript.txt').read_text(), 'one')
                self.assertFalse((self.root/'output').exists())

    async def test_shutdown_does_not_wait_longer_for_a_stop_that_came_first(self):
        (self.root/'destination-release').touch()
        self.use_recorder()
        (self.root/'spin').touch()  # Still working, so only a deadline ends the wait.
        await self.start_listener('parakeet')
        stop = asyncio.create_task(self.call('stop'))
        await self.observed('transcribing')
        async with asyncio.timeout(2):
            for command in (self.call('shutdown', timeout=.5), stop):
                with self.assertRaisesRegex(RuntimeError, 'not finished at shutdown.*the end may be missing'):
                    await command
        self.assertEqual((self.root/'last-transcript.txt').read_text(), 'one')
        self.assertFalse((self.root/'output').exists())

    async def test_command_is_not_run_when_listener_is_ended_after_stop(self):
        self.use_action()
        self.use_recorder()
        (self.root/'stuck').touch()
        for late in (False, True):  # With and without a command that is refused after the stop.
            with self.subTest(late=late), patch.object(stuck, 'STALL', .8):
                (self.root/'ran').write_text('')
                if late:
                    (self.root/'backlog').touch()
                await self.start_listener('parakeet-classic')
                await self.controller.queue.join()
                await self.call('stop')
                await self.controller.completion_task
                self.assertEqual((self.root/'ran').read_text(), 'one')
                self.assertIn('the end may be missing', self.controller.state['error'])

    async def test_cancel_ends_listener_at_once_and_delivers_nothing(self):
        (self.root/'destination-release').touch()
        self.use_recorder()
        for stopping in (False, True):
            with self.subTest(stopping=stopping):
                (self.root/'stuck').touch()
                (self.root/'is-stuck').unlink(missing_ok=True)
                await self.start_listener('parakeet')
                pid = self.controller.proc.pid
                stop = None
                if stopping:
                    stop = asyncio.create_task(self.call('stop'))
                    async with asyncio.timeout(3):
                        while not (self.root/'is-stuck').exists():
                            await asyncio.sleep(.01)
                async with asyncio.timeout(1):
                    await self.call('cancel')
                    if stop:
                        await stop
                self.assertFalse(Path(f'/proc/{pid}').exists())
                self.assertEqual((self.controller.state['state'], self.controller.state['error']), ('idle', 'cancelled'))
                self.assertFalse((self.root/'output').exists())
        with self.assertRaisesRegex(RuntimeError, 'no listener recording'):
            await self.call('cancel')
        (self.root/'stuck').unlink()
        await self.start_listener('parakeet')
        await self.call('stop')
        await self.controller.completion_task
        self.assertEqual((self.root/'output').read_text(), 'one two')

    async def test_cancel_after_listener_has_exited_but_before_delivery(self):
        close, closing, gate = self.controller._close_group, asyncio.Event(), asyncio.Event()

        async def held(proc):
            closing.set()
            await gate.wait()
            await close(proc)
        for name in ('parakeet', 'parakeet-classic'):  # The input method waits for destination-release.
            with self.subTest(name), patch.object(self.controller, '_close_group', held):
                closing.clear()
                gate.clear()
                await self.start_listener(name)
                stop = asyncio.create_task(self.call('stop'))
                async with asyncio.timeout(3):
                    await closing.wait()
                    while self.controller.listener is not None:
                        await asyncio.sleep(.01)
                cancel = asyncio.create_task(self.call('cancel'))
                await asyncio.sleep(.1)
                gate.set()
                await asyncio.gather(stop, cancel)
                self.assertEqual((self.controller.state['state'], self.controller.state['error']), ('idle', 'cancelled'))
                self.assertIn('two', (self.root/'last-transcript.txt').read_text())
        (self.root/'destination-release').touch()
        await asyncio.sleep(.1)
        self.assertFalse((self.root/'output').exists())

    async def test_cancel_while_listener_is_starting(self):
        (self.root/'destination-release').touch()
        await self.start_listener('parakeet')
        await self.call('cancel')
        launch = asyncio.create_subprocess_exec
        launching, launched = asyncio.Event(), []

        async def slow_launch(*args, **kwargs):
            launching.set()
            await asyncio.sleep(.2)
            launched.append(await launch(*args, **kwargs))
            return launched[-1]
        for name in ('parakeet', 'parakeet-classic'):
            for loading in (True, False):  # Not connected yet, or not even a process yet.
                with self.subTest(name, loading=loading), patch('asyncio.create_subprocess_exec', slow_launch):
                    (self.root/'is-loading').unlink(missing_ok=True)
                    (self.root/'loading').touch()
                    await self.call('engine', name=name)
                    launching.clear()
                    self.events.clear()
                    start = asyncio.create_task(self.call('start'))
                    async with asyncio.timeout(3):
                        await launching.wait()
                        while loading and not (self.root/'is-loading').exists():
                            await asyncio.sleep(.01)
                    async with asyncio.timeout(.8):
                        await self.call('cancel')
                        await start
                    self.assertEqual(launched[-1].returncode, -9)
                    await asyncio.sleep(.05)
                    self.assertEqual((self.controller.state['state'], self.controller.state['error']), ('idle', 'cancelled'))
                    self.assertNotIn('error', [event['state'] for event in self.events])
        (self.root/'loading').unlink()
        await self.start_listener('parakeet')
        await self.call('stop')
        await self.controller.completion_task
        self.assertEqual((self.root/'output').read_text(), 'one two')

    async def test_cancel_stops_a_delivery_that_has_begun(self):
        self.use_recorder()  # The input method waits for destination-release.
        for name in ('parakeet', 'parakeet-classic'):
            with self.subTest(name):
                await self.start_listener(name)
                await self.call('stop')
                async with asyncio.timeout(3):
                    while self.controller.delivery is None:
                        await asyncio.sleep(.01)
                async with asyncio.timeout(1):
                    await self.call('cancel')
                (self.root/'destination-release').touch()
                await asyncio.sleep(.1)
                (self.root/'destination-release').unlink()
                self.assertFalse((self.root/'output').exists())
                self.assertEqual((self.controller.state['state'], self.controller.state['error']), ('idle', 'cancelled'))

    async def test_live_action_is_not_run_while_a_failed_engine_is_closed(self):
        self.use_action()
        gate = self.root/'gate'
        action = self.home.presets/'command/90-run.action'
        action.write_text(f'#!/bin/sh\ntouch {self.root}/busy\nwhile ! [ -e {gate} ]; do sleep .01; done\ncat >> {self.root}/ran\n')
        (self.root/'bad-exit').touch()
        (self.root/'slow-group').touch()
        await self.start_listener('parakeet-classic')
        async with asyncio.timeout(5):
            while not (self.root/'busy').exists():  # The first phrase is being run.
                await asyncio.sleep(.01)
            stopping = asyncio.create_task(self.call('stop'))
            while self.controller.listener is not None:  # The failed engine is being closed.
                await asyncio.sleep(.005)
        gate.touch()
        await stopping
        await self.controller.completion_task
        self.assertEqual((self.root/'ran').read_text(), 'one')
        self.assertEqual((self.root/'last-transcript.txt').read_text(), 'two')

    async def test_stray_speech_does_not_hold_up_shutdown(self):
        self.use_action()
        await self.controller.accept('stray')
        await asyncio.sleep(.05)
        await self.call('shutdown', timeout=3)
        await asyncio.wait_for(self.serving, 5)
        self.assertFalse((self.root/'ran').exists())
        self.assertEqual((self.root/'last-transcript.txt').read_text(), 'stray')

    async def test_live_action_runs_on_the_final_phrase_of_a_clean_stop(self):
        self.use_action()
        await self.start_listener('parakeet-classic')
        await self.call('stop')
        await self.controller.completion_task
        self.assertEqual((self.root/'ran').read_text(), 'onetwo')
        self.assertEqual(self.controller.state['state'], 'idle')

    async def test_shutdown_does_not_wait_for_an_engine_that_never_answers_a_start(self):
        (self.root/'mute-start').touch()
        start = asyncio.create_task(self.call('start'))
        while self.controller.proc is None or not self.controller.pending:
            await asyncio.sleep(.01)
        proc = self.controller.proc
        await asyncio.wait_for(self.call('shutdown', timeout=.1), 5)
        with self.assertRaisesRegex(RuntimeError, 'had not started at shutdown'):
            await start
        await asyncio.wait_for(self.serving, 5)
        self.assertIsNotNone(proc.returncode)

    async def test_shutdown_does_not_wait_for_an_engine_that_never_answers_a_stop(self):
        await self.call('start')
        (self.root/'hold-stop').touch()
        proc = self.controller.proc
        stops = [asyncio.create_task(self.call('stop')) for _ in range(2)]  # The second waits for its turn.
        while not (self.root/'saw-stop').exists():
            await asyncio.sleep(.01)
        with self.assertRaisesRegex(RuntimeError, 'drain timed out'):
            await asyncio.wait_for(self.call('shutdown', timeout=.1), 5)
        for stop, problem in zip(stops, ('had not confirmed the stop at shutdown', 'is shutting down')):
            with self.assertRaisesRegex(RuntimeError, problem):
                await stop
        await asyncio.wait_for(self.serving, 5)
        self.assertIsNotNone(proc.returncode)

    async def test_a_second_shutdown_can_shorten_the_time_of_the_first(self):
        await self.call('start')
        (self.root/'hold-stop').touch()
        first = asyncio.create_task(self.call('shutdown', timeout=60))
        while not (self.root/'saw-stop').exists():
            await asyncio.sleep(.01)
        async with asyncio.timeout(5):
            for command in (self.call('shutdown', timeout=.1), first):
                with self.assertRaisesRegex(RuntimeError, 'drain timed out'):
                    await command

    async def test_every_waiting_request_is_answered_at_shutdown(self):
        for name in 'upstream-release', 'destination-release':
            (self.root/name).touch()
        await self.call('start')
        async with self.controller.lock:  # All of them wait for their turn.
            down = [asyncio.create_task(self.call('shutdown', timeout=20)) for _ in range(2)]
            await asyncio.sleep(.05)
            others = [asyncio.create_task(self.call('toggle')) for _ in range(10)]
            await asyncio.sleep(.05)
            down.append(asyncio.create_task(self.call('shutdown', timeout=20)))  # A refused toggle comes before it.
            await asyncio.sleep(.05)
        async with asyncio.timeout(10):
            results = await asyncio.gather(*down, *others, return_exceptions=True)
        self.assertEqual({result['state'] for result in results[:3]}, {'idle'}, results)
        self.assertEqual({str(result) for result in results[3:]}, {'controller is shutting down'})

    async def test_shutdown_during_a_start_keeps_to_the_deadline(self):
        (self.root/'stuck').touch()
        self.config['sounds'] = {'start': ['sleep', '8']}
        engine = self.root/'listener.py'
        engine.write_text(LISTENER_ENGINE)
        self.config['engines']['parakeet'] = {
            'protocol': 'process', 'connect_timeout': 3, 'argv': [sys.executable, str(engine), '{socket}', str(self.root)]}
        await self.call('engine', name='parakeet')
        start = asyncio.create_task(self.call('start'))
        async with asyncio.timeout(5):
            while not self.controller.capture_active:
                await asyncio.sleep(.005)
        with patch.multiple(controller_module, END_LIMIT=.2, FLUSH_LIMIT=20):
            async with asyncio.timeout(6):
                await self.call('shutdown', timeout=.2)
                with self.assertRaisesRegex(RuntimeError, 'had not started at shutdown'):
                    await start

    async def test_shutdown_refuses_a_command_already_waiting(self):
        self.use_action()
        await self.call('start')
        await self.controller.accept('waiting')
        await asyncio.sleep(.05)
        with self.assertRaisesRegex(RuntimeError, 'shutdown ended the recording'):
            await self.call('shutdown')
        await asyncio.wait_for(self.serving, 5)
        self.assertFalse((self.root/'ran').exists())
        self.assertEqual((self.root/'last-transcript.txt').read_text(), 'waiting\ndelivered')

    async def test_shutdown_refuses_a_live_command_already_waiting(self):
        self.use_action()
        await self.start_listener('parakeet-classic')
        with self.assertRaisesRegex(RuntimeError, 'shutdown ended the recording'):
            await self.call('shutdown')
        await asyncio.wait_for(self.serving, 5)
        self.assertFalse((self.root/'ran').exists())
        self.assertEqual((self.root/'last-transcript.txt').read_text(), 'one\ntwo')

    async def deadline_passed(self):
        """The time is over and the delivery that was running has been ended."""
        async with asyncio.timeout(5):
            while not self.controller.abandoned or self.controller.delivery is not None:
                await asyncio.sleep(.005)

    async def test_deadline_stops_a_preset_that_is_already_running(self):
        self.use_action()
        gate = self.root/'filter-release'
        first = self.home.presets/'command/10-wait'
        first.write_text(f'#!/bin/sh\ntouch {self.root}/filtering\nwhile ! [ -e {gate} ]; do sleep .01; done\ncat\n')
        first.chmod(0o755)
        method = self.home.inputs/'safe'
        method.write_text(f'#!/bin/sh\ncat >> {self.root}/ran\n')
        for action in (True, False):
            with self.subTest(action=action):
                if not action:
                    # The first controller has exited, so this one starts afresh.
                    (self.home.presets/'command/90-run.action').unlink()
                    gate.unlink()
                    (self.root/'filtering').unlink()
                    self.controller = Controller(self.config, self.root/'run', self.root/'state', self.home.root)
                    self.serving = asyncio.create_task(self.controller.serve())
                    async with asyncio.timeout(3):
                        while not (self.root/'run/control.sock').exists():
                            await asyncio.sleep(.01)
                (self.root/'slow-flush').touch()
                await self.start_listener('parakeet-classic')
                async with asyncio.timeout(3):
                    while not (self.root/'filtering').exists():
                        await asyncio.sleep(.01)
                down = asyncio.create_task(self.call('shutdown', timeout=.1))
                await self.deadline_passed()
                gate.touch()  # The engine is still being torn down.
                with self.assertRaisesRegex(RuntimeError, 'drain timed out'):
                    await down
                await asyncio.wait_for(self.serving, 5)
                self.assertFalse((self.root/'ran').exists())
                self.assertEqual((self.root/'last-transcript.txt').read_text(), 'one\ntwo')

    async def test_live_action_is_not_run_on_the_last_phrase_of_a_crash(self):
        self.use_action()
        await self.start_listener('parakeet-classic')
        await self.controller.queue.join()
        (self.root/'final-before-crash').touch()
        (self.root/'slow-close').touch()  # The real listener unloads its models first.
        (self.root/'crash').touch()
        await self.observed('error')
        await self.controller.completion_task
        self.assertEqual((self.root/'ran').read_text(), 'one')
        self.assertEqual((self.root/'last-transcript.txt').read_text(), 'last')

    async def test_action_waits_for_the_stop_when_speech_arrives_first(self):
        self.use_action()
        await self.call('start')
        await self.controller.accept('early ')
        await asyncio.sleep(.1)
        self.assertFalse((self.root/'ran').exists())
        await self.call('stop')
        await self.controller.completion_task
        self.assertEqual((self.root/'ran').read_text(), 'early delivered')
        self.assertEqual(self.controller.state['state'], 'idle')

    async def test_shutdown_during_a_recording_keeps_but_never_runs_the_command(self):
        self.use_action()
        await self.call('start')
        with self.assertRaisesRegex(RuntimeError, 'shutdown ended the recording'):
            await self.call('shutdown')
        await asyncio.wait_for(self.serving, 5)
        self.assertFalse((self.root/'ran').exists())
        self.assertEqual((self.root/'last-transcript.txt').read_text(), 'delivered')

    async def test_nothing_is_delivered_after_the_shutdown_deadline(self):
        # A slow method would be cancelled before it could show a late delivery.
        (self.home.inputs/'safe').write_text(f'#!/bin/sh\ncat >> {self.root}/output\n')
        await self.start_listener('parakeet-classic')
        await self.controller.queue.join()
        (self.root/'slow-flush').touch()
        with self.assertRaisesRegex(RuntimeError, 'drain timed out'):
            await self.call('shutdown', timeout=.1)
        await asyncio.wait_for(self.serving, 5)
        self.assertEqual((self.root/'output').read_text(), 'one')
        self.assertEqual((self.root/'last-transcript.txt').read_text(), 'two')

    async def test_nothing_is_delivered_after_the_deadline_while_a_stop_waits_for_listener(self):
        self.use_recorder()
        (self.root/'stuck').touch()
        await self.start_listener('parakeet-classic')  # Its delivery waits for destination-release.
        requests = [asyncio.create_task(self.call('stop'))]
        await self.observed('transcribing')
        for timeout in (.1, 60):  # A second request must not extend the first.
            requests.append(asyncio.create_task(self.call('shutdown', timeout=timeout)))
            await asyncio.sleep(.02)
        await self.deadline_passed()
        (self.root/'destination-release').touch()
        await asyncio.wait(requests, timeout=3)
        await asyncio.wait_for(self.serving, 3)
        self.assertFalse((self.root/'output').exists())
        self.assertEqual((self.root/'last-transcript.txt').read_text(), 'one')
        await asyncio.gather(*requests, return_exceptions=True)

    async def test_action_is_not_run_when_the_recording_ended_by_itself(self):
        self.use_action()
        (self.root/'cap-mode').touch()
        await self.call('start')
        await self.observed('error')
        self.assertFalse((self.root/'ran').exists())
        self.assertFalse((self.root/'output').exists())
        self.assertEqual((self.root/'last-transcript.txt').read_text(), 'delivered')
        (self.root/'cap-mode').unlink()
        self.events.clear()
        await self.call('start')
        await self.call('stop')
        await self.observed('idle')
        self.assertEqual((self.root/'ran').read_text(), 'delivered')

    async def test_engine_that_lost_its_speech_socket_is_replaced(self):
        for release in ('upstream-release', 'destination-release'):
            (self.root/release).touch()
        await self.call('start')
        await self.call('stop')
        await self.controller.completion_task
        first = self.controller.proc
        for writer in tuple(self.controller.speech_clients):
            writer.close()
        async with asyncio.timeout(3):
            while self.controller.connected.is_set():
                await asyncio.sleep(.005)
        await self.call('start')
        self.assertIsNot(self.controller.proc, first)
        self.assertTrue(self.controller.connected.is_set())
        await self.call('stop')
        await self.controller.completion_task
        self.assertEqual((self.root/'output').read_text(), 'delivereddelivered')

    async def test_cancelled_retirement_keeps_text_and_stops_the_engine(self):
        await self.start_listener('parakeet')
        proc, group = self.controller.proc, self.controller._close_group
        entered = asyncio.Event()

        async def slow(proc):
            entered.set()
            await asyncio.sleep(.2)
            await group(proc)
        self.controller._close_group = slow
        stop = asyncio.create_task(self.controller.stop())
        await asyncio.wait_for(entered.wait(), 3)
        stop.cancel()
        with self.assertRaises(asyncio.CancelledError):
            await stop
        await self.controller.kill()
        self.assertIsNotNone(proc.returncode)
        self.assertEqual((self.root/'last-transcript.txt').read_text(), 'one two')

    async def test_shutdown_deadline_keeps_phrases_still_waiting(self):
        (self.root/'last-transcript.txt').write_text('stale')
        (self.root/'last-transcript.txt').chmod(0o644)
        for text in ('first', 'second', 'third'):  # The destination is gated shut.
            await self.controller.accept(text)
        with self.assertRaisesRegex(RuntimeError, 'drain timed out'):
            await self.call('shutdown', timeout=.1)
        await asyncio.wait_for(self.serving, 3)
        kept = self.root/'last-transcript.txt'
        self.assertEqual(kept.read_text(), 'first\nsecond\nthird')
        self.assertEqual(kept.stat().st_mode & 0o777, 0o600)

    async def test_failed_phrase_survives_the_next_one(self):
        (self.root/'destination-release').touch()
        for method, text in (('failure', 'first'), ('safe', 'second')):
            self.home.select_input(method)
            await self.controller.accept(text)
            await self.controller.queue.join()
        self.assertEqual((self.root/'last-transcript.txt').read_text(), 'first\nsecond')
        self.assertEqual((self.root/'output').read_text(), 'second')

    async def test_engine_crash_closes_its_recorder(self):
        (self.root/'orphan-mode').touch()
        with contextlib.suppress(RuntimeError):
            await self.call('start')
        await self.observed('error')
        pid = int((self.root/'recorder').read_text())
        self.assertIsNone(birth(pid))
        self.assertFalse(self.controller.capture_active)

    async def test_commands_during_shutdown(self):
        await self.call('start')
        await self.call('stop')
        shutdown = asyncio.create_task(self.call('shutdown', timeout=3))
        async with asyncio.timeout(3):
            while not self.controller.lock.locked():
                await asyncio.sleep(.005)
        toggle = asyncio.create_task(self.controller.dispatch({'command': 'toggle'}))
        # A draining stage may report usage; it must not wait for the lock.
        async with asyncio.timeout(1):
            await self.controller.dispatch({'command': 'usage', 'usage': {'input_tokens': 1}})
        (self.root/'upstream-release').touch()
        (self.root/'destination-release').touch()
        await shutdown
        with self.assertRaisesRegex(RuntimeError, 'shutting down'):
            await toggle
        self.assertIsNone(self.controller.proc)

    async def test_listener_live_crash_drains_inflight_delivery_before_error(self):
        await self.start_listener('parakeet-classic')
        (self.root/'crash').touch()
        async with asyncio.timeout(3):
            while self.controller.proc is not None:
                await asyncio.sleep(.005)
        self.assertNotEqual(self.controller.state['state'], 'error')
        (self.root/'destination-release').touch()
        await self.observed('error')
        self.assertEqual((self.root/'output').read_text(), 'one')

    async def test_prompt_stop_then_shutdown_drains_delayed_upstream_and_destination(self):
        await self.call('start')
        self.events.clear()
        result = await self.call('stop')  # Upstream is gated indefinitely: stop must not await it.
        self.assertEqual(result['state'], 'transcribing')
        self.assertFalse((self.root/'output').exists())
        await self.observed('transcribing')
        with self.assertRaisesRegex(RuntimeError, 'busy'):
            await self.call('start')
        await self.call('stop')
        shutdown = asyncio.create_task(self.call('shutdown', timeout=3))
        (self.root/'upstream-release').touch()
        await self.observed('delivering')
        self.assertFalse(shutdown.done())
        self.assertFalse((self.root/'output').exists())
        (self.root/'destination-release').touch()
        result = await shutdown
        self.assertEqual((self.root/'output').read_text(), 'delivered')
        self.assertEqual(result['state'], 'idle')
        await self.observed('idle')
        await asyncio.wait_for(self.serving, 3)

    async def test_delivery_failure_is_published_after_prompt_stop(self):
        self.home.select_input('failure')
        await self.call('start')
        self.events.clear()
        self.assertEqual((await self.call('stop'))['state'], 'transcribing')
        (self.root/'upstream-release').touch()
        await self.observed('delivering')
        (self.root/'destination-release').touch()
        await self.observed('error')
        self.assertTrue(any('exited 7' in (event.get('error') or '') for event in self.events))
        with self.assertRaisesRegex(RuntimeError, 'exited 7'):
            await self.call('shutdown')
        await asyncio.wait_for(self.serving, 3)

    async def test_shutdown_drain_timeout_reports_cancellation_and_exits(self):
        await self.call('start')
        await self.call('stop')
        with self.assertRaisesRegex(RuntimeError, 'drain timed out'):
            await self.call('shutdown', timeout=.05)
        await asyncio.wait_for(self.serving, 3)
        self.assertFalse((self.root/'output').exists())

    async def test_stop_after_completed_delivery_preserves_idle_engine(self):
        (self.root/'upstream-release').touch()
        (self.root/'destination-release').touch()
        await self.call('start')
        self.events.clear()
        await self.call('stop')
        await self.observed('idle')
        self.assertEqual((await self.call('stop'))['state'], 'idle')
        self.assertIsNotNone(self.controller.proc)
        await self.call('shutdown')
        await asyncio.wait_for(self.serving, 3)

    async def test_natural_cap_delivers_without_explicit_stop(self):
        (self.root/'cap-mode').touch()
        self.events.clear()
        await self.call('start')
        await self.observed('transcribing')
        with self.assertRaisesRegex(RuntimeError, 'busy'):
            await self.call('start')
        (self.root/'upstream-release').touch()
        await self.observed('delivering')
        (self.root/'destination-release').touch()
        await self.observed('idle')
        self.assertEqual((self.root/'output').read_text(), 'delivered')
        self.assertFalse(self.controller.capture_active)
        await self.call('stop')
        await self.call('shutdown')

    async def test_explicit_stop_returns_on_natural_closure_before_late_idle_ack(self):
        (self.root/'race-mode').touch()
        await self.call('start')
        self.config['engines']['fixture']['command_timeout'] = .15
        self.events.clear()
        self.assertEqual((await self.call('stop'))['state'], 'transcribing')
        await asyncio.sleep(.3)
        self.assertEqual((await self.call('status'))['state'], 'transcribing')
        self.assertEqual(len(self.controller.pending), 1)
        self.assertFalse(self.controller.stop_ack_task.done())
        with self.assertRaisesRegex(RuntimeError, 'busy'):
            await self.call('start')
        self.config['engines']['fixture']['command_timeout'] = 3
        (self.root/'upstream-release').touch()
        await self.observed('delivering')
        (self.root/'destination-release').touch()
        await self.observed('idle')
        self.assertFalse(self.controller.stop_ack_task.done())
        with self.assertRaisesRegex(RuntimeError, 'busy'):
            await self.call('start')
        with self.assertRaises(RuntimeError):
            await self.call('engine', name='assemblyai')
        (self.root/'release-ack').touch()
        await self.call('shutdown')
        self.assertEqual((self.root/'output').read_text(), 'delivered')
        self.assertEqual(self.controller.received_segments, 1)
        self.assertFalse(self.controller.pending)

    async def test_unanswered_stop_ends_after_the_recording_is_delivered(self):
        (self.root/'race-mode').touch()  # Never answers: release-ack is missing.
        (self.root/'upstream-release').touch()
        (self.root/'destination-release').touch()
        await self.call('start')
        self.config['engines']['fixture']['command_timeout'] = .5
        self.events.clear()
        await self.call('stop')
        await self.observed('idle')
        self.assertEqual((self.root/'output').read_text(), 'delivered')
        await self.observed('error')
        self.assertIn('never answered the stop', self.controller.state['error'])
        self.assertIsNone(self.controller.proc)
        (self.root/'race-mode').unlink()
        self.config['engines']['fixture']['command_timeout'] = 3
        await self.call('start')
        await self.call('stop')
        await self.controller.completion_task
        self.assertEqual((self.root/'output').read_text(), 'delivereddelivered')

    async def test_engine_warning_is_shown_beside_a_normal_delivery(self):
        (self.root/'warn-mode').touch()
        (self.root/'upstream-release').touch()
        (self.root/'destination-release').touch()
        await self.call('start')
        await self.call('stop')
        await self.controller.completion_task
        self.assertEqual((self.root/'output').read_text(), 'delivered')
        self.assertEqual((self.controller.state['state'], self.controller.state['error']), ('idle', 'uncut'))
        (self.root/'warn-mode').unlink()
        await self.call('start')
        self.assertIsNone(self.controller.state['error'])

    async def test_shutdown_terminates_pending_natural_stop_and_completion(self):
        (self.root/'race-mode').touch()
        await self.call('start')
        await self.call('stop')
        proc = self.controller.proc
        ack, = self.controller.pending.values()
        completion = self.controller.engine_completion
        with self.assertRaisesRegex(RuntimeError, 'drain timed out'):
            await self.call('shutdown', timeout=.05)
        await asyncio.wait_for(self.serving, 3)
        self.assertIsNotNone(proc.returncode)
        for future in (ack, completion):
            self.assertEqual(future.result()['state'], 'error')
        self.assertFalse(self.controller.pending)
        self.assertFalse((self.root/'output').exists())

    async def test_shutdown_deadline_settles_late_ack_without_replacing_completion(self):
        (self.root/'race-mode').touch()
        (self.root/'destination-release').touch()
        await self.call('start')
        self.events.clear()
        await self.call('stop')
        ack, = self.controller.pending.values()
        (self.root/'upstream-release').touch()
        await self.observed('idle')
        completion = self.controller.engine_completion
        with self.assertRaisesRegex(RuntimeError, 'drain timed out'):
            await self.call('shutdown', timeout=.05)
        await asyncio.wait_for(self.serving, 3)
        self.assertEqual(ack.result()['state'], 'error')
        self.assertEqual(completion.result()['state'], 'idle')
        self.assertEqual((self.root/'output').read_text(), 'delivered')

    async def test_stop_without_closure_still_times_out(self):
        (self.root/'hold-stop').touch()
        await self.call('start')
        proc = self.controller.proc
        self.config['engines']['fixture']['command_timeout'] = .15
        with self.assertRaisesRegex(RuntimeError, 'stop acknowledgement timed out'):
            await self.call('stop')
        self.assertIsNotNone(proc.returncode)
        self.assertFalse(self.controller.capture_active)
        self.assertEqual(self.controller.engine_completion.result()['state'], 'error')

    async def test_cloud_engine_specs_and_saved_selection(self):
        for name in ('assemblyai', 'soniox', 'openai/gpt-transcribe',
                     'openai/gpt-4o-mini-transcribe', 'openai/gpt-4o-transcribe', 'openai/whisper-1'):
            with self.subTest(name=name):
                await self.call('engine', name=name)
                restored = Controller(self.config, self.root/'run', self.root/'state', self.home.root)
                self.assertEqual(restored.state['engine'], name)
                module, _, model = name.partition('/')
                args = [sys.executable, '-P', '-m', f'gruve.transcribe.cloud.{module}']
                if model:
                    args.extend(['--model', model])
                self.assertEqual(restored.spec(), {'protocol': 'jsonl', 'argv': args + ['--socket', '{socket}']})
        old = ['python3', '-m', 'bnuuy_stt.engines.xai', '--socket', '{socket}', '--max-seconds', '60']
        self.config['engines']['xai'] = {'protocol': 'jsonl', 'argv': old}
        self.assertEqual(self.controller.spec('xai')['argv'], ['python3', '-m', 'gruve.transcribe.cloud.xai', *old[3:]])
        override = {'protocol': 'jsonl', 'argv': ['custom', '--label', 'bnuuy_stt.engines.xai']}
        self.config['engines']['assemblyai'] = override
        await self.call('engine', name='assemblyai')
        self.assertEqual(self.controller.spec(), override)
        with self.assertRaisesRegex(RuntimeError, 'unknown engine'):
            await self.call('engine', name='openai/unknown')
        self.assertEqual(self.controller.state['engine'], 'assemblyai')

    async def test_unsolicited_engine_error_closes_capture(self):
        (self.root/'error-mode').touch()
        self.events.clear()
        await self.call('start')
        await self.observed('error')
        self.assertFalse(self.controller.capture_active)
        self.assertTrue((self.root/'saw-stop').is_file())
        self.assertTrue(any(event.get('state') == 'error' and event.get('error') == 'capture broke' for event in self.events))
        (self.root/'error-mode').unlink()
        started = await self.call('start')
        self.assertEqual(started['state'], 'recording')
        self.assertTrue(self.controller.capture_active)
        (self.root/'upstream-release').touch()
        (self.root/'destination-release').touch()
        await self.call('stop')
        await self.observed('idle')
        await self.call('shutdown')
        await asyncio.wait_for(self.serving, 3)

    async def test_protocol_error_before_ack_stops_capture(self):
        (self.root/'preack-mode').touch()
        result = await self.call('start')
        self.assertEqual(result['state'], 'error')
        self.assertFalse(self.controller.capture_active)
        self.assertFalse((self.root/'fixture-capture').exists())
        self.assertTrue((self.root/'saw-stop').is_file())
        (self.root/'preack-mode').unlink()
        started = await self.call('start')
        self.assertEqual(started['state'], 'recording')
        (self.root/'upstream-release').touch()
        (self.root/'destination-release').touch()
        await self.call('stop')
        await self.observed('idle')
        await self.call('shutdown')

    async def test_non_object_stop_reply_kills_engine(self):
        (self.root/'bad-stop-mode').touch()
        result = await self.call('start')
        self.assertEqual(result['state'], 'error')
        self.assertFalse(self.controller.capture_active)
        self.assertTrue(self.controller.proc is None or self.controller.proc.returncode is not None)
        await self.call('stop')
        (self.root/'bad-stop-mode').unlink()
        started = await self.call('start')
        self.assertEqual(started['state'], 'recording')
        (self.root/'upstream-release').touch()
        (self.root/'destination-release').touch()
        await self.call('stop')
        await self.observed('idle')
        await self.call('shutdown')

    async def test_burst_error_holds_lock_until_capture_closed(self):
        (self.root/'burst-mode').touch()
        (self.root/'hold-stop').touch()
        (self.root/'log-commands').touch()
        start_task = asyncio.create_task(self.call('start'))
        async with asyncio.timeout(3):
            while not (self.root/'commands').exists() or 'stop' not in (self.root/'commands').read_text():
                await asyncio.sleep(.01)
        await asyncio.sleep(.2)
        self.assertFalse(start_task.done())
        self.assertEqual((self.root/'commands').read_text().split(), ['start', 'stop'])
        (self.root/'burst-mode').unlink()
        (self.root/'hold-stop').unlink()
        (self.root/'release-stop').touch()
        result = await start_task
        self.assertEqual(result['state'], 'error')
        self.assertFalse(self.controller.capture_active)
        (self.root/'upstream-release').touch()
        (self.root/'destination-release').touch()
        self.events.clear()
        started = await self.call('start')
        self.assertEqual(started['state'], 'recording')
        await self.call('stop')
        await self.observed('idle')
        await self.call('shutdown')

    async def test_recovery_delivery_ends_in_error(self):
        (self.root/'destination-release').touch()
        (self.root/'recover-mode').touch()
        result = await self.call('start')
        self.assertIn(result['state'], ('error', 'delivering', 'transcribing'))
        self.assertFalse(self.controller.capture_active)
        async with asyncio.timeout(3):
            while not ((self.root/'output').exists() and self.controller.state['state'] == 'error'
                       and self.controller.state.get('error') and self.controller.state.get('pipeline') == 'idle'):
                await asyncio.sleep(.01)
        self.assertEqual((self.root/'output').read_text(), 'fixture transcript')
        self.assertEqual(self.controller.state['state'], 'error')
        (self.root/'recover-mode').unlink()
        started = await self.call('start')
        self.assertEqual(started['state'], 'recording')
        (self.root/'upstream-release').touch()
        await self.call('stop')
        await self.observed('idle')
        await self.call('shutdown')


PROCESS_ENGINE = '''import socket,sys,time,pathlib
socket.socket(socket.AF_UNIX).connect(sys.argv[1])
pathlib.Path(sys.argv[2]).write_text('1')
while not pathlib.Path(sys.argv[3]).exists():
 time.sleep(.01)
'''


class ProcessExitTest(unittest.IsolatedAsyncioTestCase):
    async def test_process_exit_clears_capture_active(self):
        temp = tempfile.TemporaryDirectory()
        root = Path(temp.name)
        try:
            engine = root/'engine.py'
            engine.write_text(PROCESS_ENGINE)
            home = Home(root/'home')
            home.ensure()
            ready, die = root/'ready', root/'die'
            config = {'engines': {'fixture': {'protocol': 'process', 'argv': [sys.executable, str(engine), '{socket}', str(ready), str(die)], 'connect_timeout': 3}}}
            controller = Controller(config, root/'run', root/'state', home.root)
            serving = asyncio.create_task(controller.serve())
            async with asyncio.timeout(3):
                while not (root/'run/control.sock').exists():
                    await asyncio.sleep(.01)
            reader, writer = await asyncio.open_unix_connection(str(root/'run/control.sock'))
            writer.write((json.dumps({'command': 'engine', 'name': 'fixture'})+'\n').encode())
            await writer.drain()
            self.assertTrue(json.loads(await reader.readline())['ok'])
            writer.close()
            await writer.wait_closed()
            reader, writer = await asyncio.open_unix_connection(str(root/'run/control.sock'))
            writer.write(b'{"command":"start"}\n')
            await writer.drain()
            started = json.loads(await reader.readline())
            writer.close()
            await writer.wait_closed()
            self.assertTrue(started['ok'])
            self.assertEqual(started['result']['state'], 'connected')
            self.assertTrue(controller.capture_active)
            die.touch()
            async with asyncio.timeout(3):
                while controller.state['state'] != 'error':
                    await asyncio.sleep(.01)
            self.assertFalse(controller.capture_active)
            controller.shutdown.set()
            await asyncio.wait_for(serving, 5)
        finally:
            temp.cleanup()


class StatusSizeTests(unittest.TestCase):
    def test_full_queue_does_not_disconnect_the_bar_or_mutate_the_recording(self):
        steps = ['folder/' + 't' * 240] * 128
        info = [dict(name=s, kind='provider', provider='anthropic', model='claude-haiku-5-5') for s in steps]
        row = dict(preset='cleanup', id=123, step_info=info, steps=steps, plan_revision='v1')
        state = dict(state='recording', recording_plan=dict(row, next_phrase=row), queue=[row] * 8)
        for wrapped in (state, dict(ok=True, result=state)):
            line = controller_module.status_line(wrapped)
            self.assertLess(len(line), 65536)
            got = json.loads(line)
            short = got.get('result', got)
            self.assertEqual(short['recording_plan']['next_phrase']['step_count'], 128)
            self.assertEqual(short['queue'][0]['preset'], 'cleanup')
            self.assertTrue(short['queue'][0]['details_omitted'])
            self.assertEqual(len(row['step_info']), 128)
        for extra in (dict(usage={'detail': 'u' * 65536}), dict(error='x' * 65536)):
            line = controller_module.status_line(dict(state, **extra))
            self.assertLess(len(line), 65536)
            self.assertEqual(json.loads(line)['state'], 'recording')
        ordinary = dict(state='idle', queue=[], recording_plan=None)
        self.assertEqual(json.loads(controller_module.status_line(ordinary)), ordinary)


if __name__ == '__main__':
    unittest.main()
