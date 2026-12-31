"""Trying a script from the page. Offline it runs in a sandbox, and a real test needs an approval first."""
import threading
from unittest.mock import patch

from .script_testing import ScriptPageCase
from PySide6.QtCore import Qt
from PySide6.QtTest import QTest
from PySide6.QtWidgets import QLabel

from .script_send import SendReview
from ..filter_studio import nodes, trials
from ...core import paths
from ...core.signin import keys


class TryingTests(ScriptPageCase):
    def tried(self):
        self.wait(lambda: self.page.sample.finished)
        self.wait(lambda: not self.page.sample.running)
        return self.page.sample

    def test_the_draft_runs_only_when_asked_and_old_results_go_away(self):
        page = self.open(step=dict(type='file', name='10-tidy.py'))
        self.write(nodes.FUNCTION.replace('return text', 'return text.strip() + "!"'))
        self.assertEqual(page.sample.output.toPlainText(), '')
        QTest.keyClick(page.code.surface, Qt.Key_F5)
        self.assertEqual(self.tried().output.toPlainText(), 'Send my notes to the blue folder.!')
        self.assertIn('Done', page.sample.status.text())
        self.assertEqual((self.presets / 'notes' / '10-tidy.py').read_text(), nodes.STARTER)
        page.sample.input.setPlainText('another')
        self.assertEqual(page.sample.output.toPlainText(), '')

    def test_failing_and_empty_results_say_what_a_dictation_would_do(self):
        page = self.open()
        for body, told in (('return " "', 'original words'), ('raise ValueError("oops")', 'failed')):
            self.write(nodes.FUNCTION.replace('return text', body))
            page.sample.finished = None
            page.sample.button.click()
            self.assertIn(told, self.tried().status.text())
        self.assertIn('oops', page.sample.output.toPlainText())

    def test_a_stopped_run_shows_nothing_and_leaving_ends_it(self):
        page, entered = self.open(step=dict(type='file', name='10-tidy.py')), threading.Event()

        def hold(source, text, cancelled, **options):
            entered.set()
            cancelled.wait(3)
            return {'output': 'old', 'stderr': '', 'exit': 0}

        with patch.object(nodes, 'preview', side_effect=hold):
            for stop in (page.sample.button.click, lambda: page.sample.input.setPlainText('changed')):
                entered.clear()
                page.sample.button.click()
                self.wait(entered.is_set)
                stop()
                self.wait(lambda: not page.sample.running)
                self.assertEqual((page.sample.output.toPlainText(), page.sample.status.text()), ('', 'Stopped'))
            entered.clear()
            page.sample.button.click()
            self.wait(entered.is_set)
            self.shell.back()
            self.assertTrue(page.sample.finished.wait(1))

    def test_a_model_is_not_called_offline(self):
        page = self.open('cleanup-luna', dict(type='file', name='10-cleanup.py'))
        with patch.object(trials, 'send', side_effect=AssertionError('Nobody approved this')):
            page.sample.button.click()
            self.assertIn('Nothing was sent', self.tried().status.text())
            self.assertEqual(page.sample.output.toPlainText(), '')
            page.sample.real.click()  # These settings are not the ones that the keys belong to.
            self.wait(lambda: page.sample.output.toPlainText())
        self.assertIn('other settings', page.sample.output.toPlainText())
        self.assertIs(self.shell.current, page)


class RealTestTests(ScriptPageCase):
    """What leaves the computer. Nothing here does."""

    def setUp(self):
        super().setUp()
        self.enterContext(patch.object(paths, 'settings_folder', return_value=self.home.root))
        self.enterContext(patch.object(keys, 'availability', return_value={'openai': 'stored', 'anthropic': 'not set'}))
        self.send = self.enterContext(patch.object(trials, 'send', return_value='An answer'))

    def ask(self):
        self.page.sample.real.click()
        self.wait(lambda: isinstance(self.shell.current, SendReview))
        return self.shell.current

    def test_exactly_what_was_shown_is_sent_once_and_only_after_approval(self):
        page = self.open('cleanup-luna', filename='system-prompt.md')
        self.write('A draft prompt that is not saved.')
        page.sample.input.setPlainText('um, the <b>blue</b> folder')
        self.assertEqual(page.sample.real.text(), 'Test with OpenAI…')
        review = self.ask()
        shown = ' '.join(widget.text() for widget in review.findChildren(QLabel))
        for fact in ('OpenAI', 'api.openai.com', 'gpt-6-luna', 'Low', 'Priority', 'API key'):
            self.assertIn(fact, shown)
        self.assertEqual(review.sample.toPlainText(), 'um, the <b>blue</b> folder')
        self.assertEqual(review.prompt.toPlainText(), 'A draft prompt that is not saved.\n')
        self.assertTrue(review.decline.hasFocus())
        QTest.keyClick(review.decline, Qt.Key_Return)  # A stray Enter must not approve anything.
        self.assertIs(self.shell.current, page)
        self.send.assert_not_called()

        review = self.ask()
        review.send.click()
        self.wait(lambda: page.sample.output.toPlainText())
        self.send.assert_called_once()
        self.assertIs(self.send.call_args.args[0], review.request)
        self.assertIs(self.send.call_args.kwargs['approved'], True)
        self.assertEqual(page.sample.output.toPlainText(), 'An answer')
        self.assertIn('gpt-6-luna answered', page.sample.status.text())
        self.assertNotIn('draft', (self.presets / 'cleanup-luna' / 'system-prompt.md').read_text())

    def test_both_answers_and_the_warnings_are_always_in_sight(self):
        page = self.open('cleanup-luna', filename='system-prompt.md')
        self.write('Another line of the instructions.\n' * 90)
        page.sample.input.setPlainText('Many words to look at. ' * 90)
        review = self.ask()
        notes = [widget for widget in review.findChildren(QLabel) if widget.text().startswith(('Nothing else', 'Once it'))]
        self.assertEqual(len(notes), 2)
        self.check_sight(review.decline, review.send, *notes)
        for field in (review.sample, review.prompt):
            self.assertGreater(field.verticalScrollBar().maximum(), 0)

    def test_an_answer_that_was_paid_for_is_shown_although_the_text_changed(self):
        page, entered, release = self.open('cleanup-luna', filename='system-prompt.md'), threading.Event(), threading.Event()

        def answer(request, approved, cancelled):
            entered.set()
            release.wait(3)
            return 'Late answer'

        self.send.side_effect = answer
        self.ask().send.click()
        self.wait(entered.is_set)
        self.write('Something else.')
        release.set()
        self.wait(lambda: page.sample.output.toPlainText() == 'Late answer')
        self.assertIn('changed the text since', page.sample.status.text())

    def test_without_a_key_it_says_how_to_add_one(self):
        page = self.open('cleanup-haiku', dict(type='file', name='10-cleanup.py'))
        page.sample.real.click()
        self.wait(lambda: page.sample.output.toPlainText())
        self.assertIn('gruve keys set anthropic', page.sample.output.toPlainText())
        self.assertIs(self.shell.current, page)
