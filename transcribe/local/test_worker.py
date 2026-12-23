"""Exercise the native worker pipe contract without models or audio hardware."""
import contextlib
from pathlib import Path
import sys
import tempfile
import textwrap
import unittest
from unittest.mock import patch
import wave

from . import worker as local


class LocalTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.binary = self.root / "worker"
        self.enterContext(patch.object(local, "BINARY", self.binary))
        self.enterContext(patch.object(local.weights, "model_root", return_value=self.root))
        self.raw = self.root / "recording.pcm"
        self.raw.write_bytes(b"first")
        self.wav = self.root / "prepared.wav"

    def install(self, body):
        self.binary.write_text(f"#!{sys.executable}\nimport sys, json, time\n" + textwrap.dedent(body))
        self.binary.chmod(0o700)

    def provider(self, model=local.NEMOTRON, language="en"):
        directory = self.root / model
        directory.mkdir(exist_ok=True)
        for name in local.weights.filenames(model):
            (directory / name).touch()
        provider = local.LocalProvider(model, language)
        self.addCleanup(provider.close)
        return provider

    def transcribe(self, provider, timeout=2):
        with contextlib.ExitStack() as cleanup:
            return provider.transcribe_recording(self.wav, timeout, None, cleanup, provider.language)

    def test_cold_begin_before_ready_then_reuse_after_empty_result(self):
        self.install('''
            for index in range(2):
                begin = json.loads(input())
                assert begin['command'] == 'begin'
                with open(begin['path']) as audio:
                    print('{"state":"started"}', flush=True)
                    if index == 0:
                        print('{"state":"ready"}', flush=True)
                    assert json.loads(input()) == {'command': 'finish'}
                    print(json.dumps({'state': 'done', 'text': audio.read()}), flush=True)
        ''')
        provider = self.provider()
        worker = provider.worker
        self.assertFalse(provider.TRIM_SILENCE)
        for text in ("", "second"):
            self.assertIsNone(provider.preflight())
            self.raw.write_text(text)
            provider.begin_capture(self.raw)
            self.raw.unlink()
            self.assertEqual(self.transcribe(provider), text)
            self.assertIs(provider.worker, worker)

    def test_coalesced_ready_started_and_worker_death_during_capture(self):
        self.install('''
            assert json.loads(input())['command'] == 'begin'
            print('{"state":"ready"}\\n{"state":"started"}', flush=True)
        ''')
        provider = self.provider()
        provider.begin_capture(self.raw)
        self.assertTrue(provider.ready)
        worker = provider.worker
        worker.wait(timeout=2)
        with self.assertRaisesRegex(RuntimeError, "finish failed"):
            self.transcribe(provider)
        self.assertIsNone(provider.worker)
        provider.preflight()
        self.assertIsNot(provider.worker, worker)

    def test_abandoned_stream_is_retired_before_next_capture(self):
        self.install('''
            assert json.loads(input())['command'] == 'begin'
            print('{"state":"started"}', flush=True)
            sys.stdin.read()
        ''')
        provider = self.provider()
        provider.begin_capture(self.raw)
        worker = provider.worker
        # Finalizing the recorder failed, bypassing transcribe_recording.
        provider.preflight()
        self.assertIsNotNone(worker.returncode)
        self.assertIsNot(provider.worker, worker)
        provider.begin_capture(self.raw)

    def test_partial_line_does_not_block_past_begin_deadline(self):
        self.install('''
            input()
            print('{"state":', end='', flush=True)
            time.sleep(10)
        ''')
        provider = self.provider()
        worker = provider.worker
        with patch.object(local, "BEGIN_TIMEOUT", 0.2), self.assertRaisesRegex(RuntimeError, "begin failed"):
            provider.begin_capture(self.raw)
        self.assertIsNotNone(worker.returncode)
        self.assertIsNone(provider.worker)

    def test_offline_load_and_decode_have_separate_deadlines(self):
        self.install('''
            assert sys.argv[-2:] == ['--language', 'de']
            print('{"state":"ready"}', flush=True)
            for line in sys.stdin:
                command = json.loads(line)
                assert command['command'] == 'transcribe' and command['path'].endswith('prepared.wav')
                print('{"state":"done","text":"hallo"}', flush=True)
        ''')
        provider = self.provider("whisper-base", "de")
        self.assertTrue(provider.TRIM_SILENCE)
        provider.begin_capture(self.raw)
        with patch.object(provider, "_exchange", wraps=provider._exchange) as exchange:
            for frames in (20 * 16000, 20 * 16000 + 1):
                with wave.open(str(self.wav), "wb") as audio:
                    audio.setparams((1, 2, 16000, 0, "NONE", ""))
                    audio.writeframes(bytes(2 * frames))
                self.assertEqual(self.transcribe(provider), "hallo")
            self.assertEqual([call.args for call in exchange.call_args_list],
                             [("load", 120), ("transcribe", 2), ("transcribe", 4)])

    def test_segments_are_passed_on_only_while_recording_and_only_when_wanted(self):
        self.install('''
            print('{"state":"ready"}', flush=True)
            for line in sys.stdin:
                command = json.loads(line)
                if command['command'] == 'prepare':
                    assert command['spans'] == [[0, 5]]
                    if command['report']:
                        print('{"state":"segment","start_ms":0,"end_ms":5,"text":"one","final":false}', flush=True)
                elif command['command'] == 'transcribe':
                    print('{"state":"segment","start_ms":0,"end_ms":5,"text":"late","final":true}', flush=True)
                    print('{"state":"done","text":"one two"}', flush=True)
        ''')
        with wave.open(str(self.wav), "wb") as audio:
            audio.setparams((1, 2, 16000, 0, "NONE", ""))
        provider = self.provider("whisper-base")
        provider.prepare(self.raw, [(0, 5)], [])
        provider.prepare(self.raw, None, [])
        self.assertEqual(self.transcribe(provider), "one two")
        heard = []
        provider.on_segment = heard.append
        provider.prepare(self.raw, [(0, 5)], [])
        local.select.select([provider.worker.stdout], [], [], 2)
        provider.read_segments()
        self.assertEqual(self.transcribe(provider), "one two")
        self.assertEqual(heard, [{"start_ms": 0, "end_ms": 5, "text": "one", "final": False}])

    def test_an_outdated_guess_does_not_use_up_the_time_for_the_recording(self):
        self.install('''
            print('{"state":"ready"}', flush=True)
            for line in sys.stdin:
                time.sleep(0.6)
                if json.loads(line)['command'] == 'transcribe':
                    print('{"state":"done","text":"words"}', flush=True)
        ''')
        with wave.open(str(self.wav), "wb") as audio:
            audio.setparams((1, 2, 16000, 0, "NONE", ""))
        provider = self.provider("whisper-base")
        provider.wait_ready()
        provider.prepare(self.raw, [(0, 5)], [])
        with contextlib.ExitStack() as cleanup:
            self.assertEqual(provider.transcribe_recording(self.wav, 1, None, cleanup, "en"), "words")
        provider.each, provider.pauses = True, [1, 2, 3]
        with patch.object(provider, "_exchange") as exchange:
            self.transcribe(provider)
        self.assertEqual(exchange.call_args.args, ("transcribe", 8))
        # Two short parts, and the remaining minute still needs several windows.
        with wave.open(str(self.wav), "wb") as audio:
            audio.setparams((1, 2, 16000, 0, "NONE", ""))
            audio.writeframes(bytes(2 * 64 * 16000))
        provider.pauses = [2 * 16000, 4 * 16000]
        with patch.object(provider, "_exchange") as exchange:
            self.transcribe(provider)
        self.assertEqual(exchange.call_args.args, ("transcribe", 12))

    def test_only_engines_that_report_segments_accept_the_option(self):
        argv = ["engine", "--socket", "/unused", "--model", "whisper-base", "--segments=each"]
        with patch.object(sys, "argv", argv), patch.object(local.batch, "serve", return_value=0) as serve:
            self.assertEqual(local.batch.main(local.LocalProvider, models=["whisper-base"]), 0)
            self.assertTrue(serve.call_args.args[1].each)
            serve.reset_mock()
            argv[4] = local.NEMOTRON
            with patch.object(local.batch, "emit") as emit:
                self.assertEqual(local.batch.main(local.LocalProvider, models=[local.NEMOTRON]), 1)
            emit.assert_called_once_with("error", error=f"{local.NEMOTRON} reports no segments")
            serve.assert_not_called()
            with patch("sys.stderr"), self.assertRaises(SystemExit):
                local.batch.main(lambda model, language: self.fail("must not start"), models=["whisper-base"])

    def test_a_guess_for_a_lost_recording_never_reaches_the_next_one(self):
        self.install('''
            print('{"state":"ready"}', flush=True)
            for line in sys.stdin:
                print('{"state":"segment","start_ms":0,"end_ms":5,"text":"old","final":true}', flush=True)
        ''')
        provider = self.provider("whisper-base")
        provider.on_segment = self.fail
        provider.wait_ready()
        provider.prepare(self.raw, [(0, 5)], [])
        local.select.select([provider.worker.stdout], [], [], 2)
        # Finalizing the recorder failed, bypassing transcribe_recording.
        provider.preflight()
        provider.read_segments()

    def test_worker_death_during_a_head_start_does_not_cost_the_text(self):
        self.install('''
            print('{"state":"ready"}', flush=True)
            for line in sys.stdin:
                if json.loads(line)['command'] == 'prepare':
                    sys.exit(1)
                print('{"state":"done","text":"words"}', flush=True)
        ''')
        with wave.open(str(self.wav), "wb") as audio:
            audio.setparams((1, 2, 16000, 0, "NONE", ""))
        provider = self.provider("whisper-base")
        worker = provider.worker
        provider.prepare(self.raw, [(0, 5)], [])
        worker.wait(timeout=2)
        provider.prepare(self.raw, None, [])
        self.assertEqual(self.transcribe(provider), "words")
        self.assertIsNot(provider.worker, worker)

    def test_a_worker_that_dies_after_stop_is_replaced_once(self):
        log = self.root / "log"
        with wave.open(str(self.wav), "wb") as audio:
            audio.setparams((1, 2, 16000, 0, "NONE", ""))
        # The guess is still being decoded, or the model still loading, at stop.
        for name, body in {
            "decoding": "print(READY, flush=True); input(); input(); sys.exit(1)",
            "loading": "input(); time.sleep(0.3); print(READY + '\\n' + ERROR, flush=True); sys.exit(1)",
        }.items():
            with self.subTest(name):
                log.unlink(missing_ok=True)
                self.install(f'''
                    READY, ERROR = '{{"state":"ready"}}', '{{"state":"error"}}'
                    log = open({str(log)!r}, "a+")
                    log.seek(0)
                    first = not log.read()
                    print("start", file=log, flush=True)
                    if first:
                        {body}
                    print(READY, flush=True)
                    print(input(), file=log, flush=True)
                    print('{{"state":"done","text":"words"}}', flush=True)
                    sys.stdin.read()
                ''')
                provider = self.provider("whisper-base")
                provider.each, provider.pauses = True, [1, 2]
                provider.prepare(self.raw, [(0, 5)], [])
                self.assertIsNone(provider.worker.poll())
                self.assertEqual(self.transcribe(provider), "words")
                starts = log.read_text().splitlines()
                self.assertEqual(starts[:2], ["start", "start"])
                self.assertEqual(local.json.loads(starts[2]), {
                    "command": "transcribe", "path": str(self.wav), "pauses": [1, 2], "each": True})
                self.assertEqual(provider.pauses, [])

    def test_only_a_failed_head_start_is_tried_again_and_never_a_timeout(self):
        log = self.root / "log"
        with wave.open(str(self.wav), "wb") as audio:
            audio.setparams((1, 2, 16000, 0, "NONE", ""))
        for guess, body, starts in (
                (True, "sys.exit(1)", 2), (False, "sys.exit(1)", 1), (True, "time.sleep(10)", 1)):
            with self.subTest(guess=guess, body=body):
                log.unlink(missing_ok=True)
                self.install(f'''
                    print("start", file=open({str(log)!r}, "a"), flush=True)
                    print('{{"state":"ready"}}', flush=True)
                    while json.loads(input())["command"] != "transcribe":
                        pass
                    {body}
                ''')
                provider = self.provider("whisper-base")
                provider.wait_ready()
                if guess:
                    provider.prepare(self.raw, [(0, 5)], [])
                with self.assertRaisesRegex(RuntimeError, "^whisper-base: transcribe failed$"):
                    self.transcribe(provider, 0.3)
                self.assertEqual(log.read_text().count("start"), starts)

    def test_a_worker_that_always_dies_is_reported_at_the_end(self):
        self.install("sys.exit(1)")
        provider = self.provider("whisper-base")
        provider.on_segment = self.fail
        provider.worker.wait(timeout=2)
        provider.prepare(self.raw, [(0, 5)], [])
        provider.read_segments()
        with self.assertRaisesRegex(RuntimeError, "^whisper-base: load failed$"):
            self.transcribe(provider)

    def test_invalid_done_never_exposes_reply_and_reaps_worker(self):
        self.install('''
            input()
            print('{"state":"started"}\\n{"state":"ready"}', flush=True)
            input()
            print('{"state":"done","text":["sensitive"]}', flush=True)
            sys.stdin.read()
        ''')
        provider = self.provider()
        worker = provider.worker
        provider.begin_capture(self.raw)
        with self.assertRaisesRegex(RuntimeError, f"^{local.NEMOTRON}: finish failed$"):
            self.transcribe(provider)
        self.assertIsNotNone(worker.returncode)
        self.assertIsNone(provider.worker)

    def test_unavailable_model_and_unsupported_language_fail_before_capture(self):
        provider = self.provider()
        with self.assertRaisesRegex(RuntimeError, "not installed"):
            provider.preflight()
        self.install('raise AssertionError("must not launch")')
        (self.root / local.NEMOTRON / "tokens.txt").unlink()
        with self.assertRaisesRegex(RuntimeError, "--prefetch"):
            provider.preflight()
        provider = self.provider(language="es")
        with self.assertRaisesRegex(RuntimeError, "^Nemotron is English only$"):
            provider.preflight()
        self.assertIsNone(provider.worker)

    def test_prefetch_rejects_load_error(self):
        self.install('''
            print('{"state":"error"}', flush=True)
            sys.stdin.read()
        ''')
        directory = self.root / "whisper-base"
        directory.mkdir()
        for name in local.weights.filenames(directory.name):
            (directory / name).touch()
        with self.assertRaisesRegex(RuntimeError, "^whisper-base: load failed$"):
            local._verify(directory.name)
