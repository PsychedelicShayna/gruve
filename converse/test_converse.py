"""Talking with an agent and with a model, both stand-ins."""
import io
import os
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import patch

from . import acp, agent, chat
from .pager import launch

AGENT = '''
import json, sys
for line in sys.stdin:
    message = json.loads(line)
    result = {'sessionId': 'one'} if message['method'] == 'session/new' else {}
    if message['method'] == 'session/prompt':
        assert message['params']['sessionId'] == 'one'
        text = 'heard ' + message['params']['prompt'][0]['text']
        print(json.dumps({'method': 'session/update', 'params': {'update': {
            'sessionUpdate': 'agent_message_chunk', 'content': {'text': text}}}}))
    print(json.dumps({'id': message['id'], 'result': result}), flush=True)
'''


class AgentTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.settings = Path(directory.name) / 'agent.toml'
        environment = patch.dict(os.environ, GRUVE_LISTENER_HOME=directory.name)
        environment.start()
        self.addCleanup(environment.stop)

    def test_sends_every_phrase_in_one_session_and_prints_the_answers(self):
        program = self.settings.with_suffix('.py')
        program.write_text(AGENT)
        self.settings.write_text(f'argv = {[sys.executable, str(program)]}\n')
        said = io.StringIO()
        with patch.object(agent, 'receive', return_value=['git log dash dash oneline', 'back slash single quote', 'stop']), \
                patch.object(sys, 'argv', ['agent', '--terminal']), redirect_stdout(said), redirect_stderr(io.StringIO()):
            agent.main()
        self.assertEqual(said.getvalue(), 'heard git log --oneline\nheard \\ \'\nheard stop\n')

    def test_a_spoken_new_line_separates_two_commands(self):
        self.assertEqual(agent.write_symbols('cd src slash main newline git  status'), 'cd src/main\ngit status')

    def test_starts_no_agent_that_nobody_chose(self):
        with self.assertRaisesRegex(RuntimeError, 'agent.toml'):
            acp.chosen_agent()

    def test_an_agent_that_ends_fails_open_and_later_calls(self):
        for script in ('read request', 'sleep 4 & read request'):  # The second leaves a program that holds its output.
            with self.subTest(script), patch.object(acp, 'DRAIN_TIME', .2):
                self.fails_open_and_later_calls(['sh', '-c', script])

    def test_a_long_request_does_not_wait_for_a_program_the_agent_left_behind(self):
        with patch.object(acp, 'DRAIN_TIME', .2):
            connection = acp.Agent(['sh', '-c', 'sleep 5 <&0 & head -c 1 >/dev/null'], '.')
            self.addCleanup(connection.proc.stdout.close)
            self.addCleanup(connection.close)
            begun = time.monotonic()
            with self.assertRaisesRegex(RuntimeError, 'the agent has ended'):
                connection.call('session/prompt', {'text': 'x' * 1_000_000})
            self.assertLess(time.monotonic() - begun, 3)

    def fails_open_and_later_calls(self, argv):
        connection = acp.Agent(argv, '.')
        self.addCleanup(connection.proc.stdout.close)
        self.addCleanup(connection.close)
        failures = []

        def call():
            for _ in range(2):
                try:
                    connection.initialize()
                except RuntimeError as failure:
                    failures.append(str(failure))

        calling = threading.Thread(target=call, daemon=True)
        calling.start()
        calling.join(3)
        self.assertEqual(failures, ['initialize: the agent has ended', 'the agent has ended'])

    def test_a_fallback_route_that_never_gets_ready_is_ended(self):
        started, popen = [], subprocess.Popen

        def track(*args, **kwargs):
            started.append(popen([sys.executable, '-c', 'import time; time.sleep(60)'], stdin=subprocess.DEVNULL))
            return started[-1]

        with patch('subprocess.Popen', track), patch.object(launch, 'wait_for_socket', side_effect=TimeoutError), \
                self.assertRaises(TimeoutError):
            launch.start_fallback('dictation:print', self.settings.with_suffix('.sock'))
        self.assertIsNotNone(started[0].returncode)


class ChatTests(unittest.TestCase):
    def test_collects_until_submit_and_keeps_the_conversation(self):
        asked, spoken = [], []

        def respond(body, timeout):
            asked.append((body['input'][0]['content'], body.get('previous_response_id')))
            return f'answer {len(asked)}', f'id {len(asked)}'

        with patch.object(chat, 'respond', respond), patch.object(chat, 'speak', spoken.append), \
                redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            talk = chat.Chat(chat.parse_args([]))
            for phrase in 'What time', 'is it? Enter.', 'send', 'Thanks, submit':
                talk.handle(phrase)
        self.assertEqual(asked, [('What time is it?', None), ('Thanks,', 'id 1')])
        self.assertEqual(spoken, ['answer 1', 'answer 2'])


if __name__ == '__main__':
    unittest.main()
