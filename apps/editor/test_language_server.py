"""The language server: with one that misbehaves on request, and with the real one."""
from pathlib import Path
import random
import tempfile
import unittest
from unittest.mock import patch

from .testing import QtCase, ServedCase, needs_pyright
from . import language_server
from .drive import wait
from .language_server import RESTARTS, LanguageServer, Messages, frame
from .processes import running


class MessageTests(unittest.TestCase):
    def test_messages_arrive_in_any_pieces(self):
        sent = [{'id': number, 'result': 'é🪐\r\n\r\n' * number} for number in range(9)]
        stream, choice = b''.join(map(frame, sent)), random.Random(2)
        for _ in range(20):
            messages, received, at = Messages(), [], 0
            while at < len(stream):
                size = choice.choice((1, 2, 17, 90, 400))
                received += messages.feed(stream[at:at + size])
                at += size
            self.assertEqual([{'id': message['id'], 'result': message['result']} for message in received], sent)

    def test_what_is_no_message_is_an_error(self):
        for data in (b'hello\r\n\r\n', b'Content-Length: -1\r\n\r\n', b'Content-Length: 99999999999\r\n\r\n',
                     b'Content-Length: 3\r\n\r\n{]}'):
            with self.subTest(data=data), self.assertRaises(ValueError):
                list(Messages().feed(data))


class StandInTests(ServedCase):
    def setUp(self):
        super().setUp()
        self.found, self.states = [], []
        self.server.found.connect(lambda *found: self.found.append(found))
        self.server.state_changed.connect(self.states.append)

    def wait_for(self, state):
        wait(lambda: self.server.state == state, what=state)

    def test_problems_of_each_version(self):
        address = self.server.open('a b.py', 'fine\nwrong')
        self.assertTrue(address.endswith('/a_b.py'))
        wait(lambda: self.found)
        self.assertEqual((self.states, self.server.waiting), (['starting', 'ready'], {}))
        self.assertEqual(self.found[0][:2], (address, 1))
        self.assertEqual(self.found[0][2][0]['range']['start'], {'line': 1, 'character': 0})
        self.assertEqual(self.server.change(address, 'fine\nwrong'), 1)  # It would not answer to that.
        self.assertEqual(self.server.change(address, 'wrong wrong'), 2)
        wait(lambda: len(self.found) == 2)
        self.assertEqual((self.found[1][1], len(self.found[1][2])), (2, 2))

    def test_it_learns_where_the_libraries_are(self):
        self.server.libraries = {'orchard': '/somewhere'}
        address = self.server.open('a', '')
        wait(lambda: self.found)
        self.server.change(address, 'settings')
        wait(lambda: len(self.found) == 2)
        self.assertEqual(self.found[1][2][0]['message'], "['/libraries']")

    def test_an_answer_about_an_earlier_version_is_ignored(self):
        address = self.server.open('a', 'wrong')
        wait(lambda: self.found)
        self.server.change(address, 'old wrong')
        self.server.change(address, 'wrong')
        wait(lambda: len(self.found) == 2)
        self.assertEqual([version for _, version, _ in self.found], [1, 3])

    def test_several_texts(self):
        first, second = self.server.open('a', 'wrong'), self.server.open('a', 'fine')
        wait(lambda: len(self.found) == 2)
        self.assertEqual({address: len(problems) for address, _, problems in self.found}, {first: 1, second: 0})
        self.assertEqual(len(running), 1)

    def test_it_ends_when_no_text_is_left_for_a_while(self):
        self.server.idle.setInterval(20)
        address = self.server.open('a', '')
        self.wait_for('ready')
        self.server.close(address)
        self.server.close(address)
        self.wait_for('stopped')
        wait(lambda: not running)
        self.server.open('b', 'wrong')
        wait(lambda: self.found)

    def test_after_an_accident_it_starts_again_with_what_is_open(self):
        address = self.server.open('a', 'crash')
        self.wait_for('ready')
        self.wait_for('stopped')
        self.server.change(address, 'wrong')
        wait(lambda: self.found)
        self.assertEqual(self.found[0][1], 2)

    def test_it_is_given_up_when_that_does_not_help(self):
        for text in ('crash', 'nonsense'):
            with self.subTest(text=text):
                address = self.server.open('a', text)
                self.wait_for('failed')
                self.assertEqual(self.states.count('starting'), RESTARTS + 1)
                self.assertEqual(self.server.change(address, 'fine'), 2)  # The editor does not have to know.
                self.server.close(address)
                wait(lambda: not running)
                self.states.clear()
        self.found.clear()
        self.server.open('b', 'wrong')  # Another text is worth another try.
        wait(lambda: self.found)

    def test_one_that_never_starts(self):
        self.server.deadline.setInterval(30)
        for command in (['/usr/bin/cat'], ['/usr/bin/true'], ['/nowhere']):
            with self.subTest(command=command), \
                    patch.object(language_server, 'enclose', lambda *_, answer=command, **__: answer):
                self.server.open('a', '')
                self.wait_for('failed')
                self.assertEqual(self.states.count('starting'), RESTARTS + 1)
                self.states.clear()
        wait(lambda: not running)
        self.assertFalse(self.server.pause.isActive())

    def test_it_stays_stopped_when_it_is_stopped_while_it_starts(self):
        self.server.open('a', '')
        self.wait_for('starting')
        self.server.stop()
        self.assertEqual(self.states, ['starting', 'stopped'])
        self.assertFalse(self.server.pause.isActive())
        wait(lambda: not running)

    def test_names(self):
        answers = []
        address = self.server.open('a', '')
        self.server.complete(address, 0, 0, answers.append)
        self.assertEqual(answers, [None])  # It is not there yet, and nobody waits for it.
        self.wait_for('ready')
        self.server.complete(address, 0, 0, answers.append)
        wait(lambda: len(answers) == 2)
        self.assertEqual(answers[1]['items'][0]['label'], 'split')
        self.server.complete(address, 0, 0, answers.append)
        self.server.stop()
        self.assertEqual(answers[2:], [None])


@needs_pyright
class PyrightTests(QtCase):
    def setUp(self):
        self.found = []
        libraries = tempfile.TemporaryDirectory()
        self.addCleanup(libraries.cleanup)
        self.package = Path(libraries.name, 'orchard')
        self.package.mkdir()
        (self.package / '__init__.py').write_text('def pick(apples: int) -> str: ...\n')
        self.server = LanguageServer({'orchard': self.package})
        self.server.found.connect(lambda *found: self.found.append(found))
        self.addCleanup(self.end)

    def end(self):
        self.server.stop()
        wait(lambda: not running)

    def test_problems_and_names(self):
        address = self.server.open('a.py', 'from orchard import pick, eat\npick(1).upp\nnowhere\n')
        wait(lambda: self.found, 30)
        said = ' '.join(problem['message'] for problem in self.found[0][2])
        self.assertIn('"eat" is unknown', said)
        self.assertIn('"nowhere" is not defined', said)
        self.assertNotIn('"pick"', said)  # The library is found, and what it says is known.

        answers = []
        self.server.complete(address, 1, 11, answers.append)
        wait(lambda: answers)
        self.assertIn('upper', [item['label'] for item in answers[0]['items']])

    def test_a_library_can_be_a_single_file(self):
        """The text can use it, and sees nothing else of the package that it is from."""
        self.server.libraries = {'farm/orchard.py': self.package / '__init__.py', 'farm/gone.py': '/nowhere'}
        (self.package / 'barn.py').write_text('')
        self.server.open('a.py', 'from farm.orchard import pick\npick(aples=1)\nimport farm.barn\n')
        wait(lambda: self.found, 30)
        said = [(problem['range']['start']['line'], problem['message']) for problem in self.found[0][2]]
        self.assertEqual({line for line, _ in said}, {1, 2})
        self.assertIn((1, 'No parameter named "aples"'), said)
        self.assertIn((1, 'Argument missing for parameter "apples"'), said)

    def test_no_file_can_be_reached(self):
        self.server.open('a.py', 'import gruve\nimport numpy_that_is_not_there\nimport json\n')
        wait(lambda: self.found, 30)
        self.assertEqual({problem['range']['start']['line'] for problem in self.found[0][2]}, {0, 1})


if __name__ == '__main__':
    unittest.main()
