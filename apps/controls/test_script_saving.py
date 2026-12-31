"""Saving scripts and prompts from the page, also when someone else is faster."""
import threading
from unittest.mock import patch

from .script_testing import ScriptPageCase
from .script_compare import Differences, compare
from ..filter_studio import nodes
from ...shape.filters import chain, gallery

BANG = nodes.STARTER.replace('return text', 'return text + "!"')


class SavingTests(ScriptPageCase):
    def test_a_save_waits_for_the_recording_and_then_finishes_by_itself(self):
        page = self.open(step=dict(type='file', name='10-tidy.py'))
        path = self.presets / 'notes' / '10-tidy.py'
        self.write(nodes.FUNCTION.replace('return text', 'return text + "!"'))
        with chain.scripts_in_use(self.home):
            page.save_script.click()
            self.wait(lambda: page.waiting)
            self.assertEqual((page.save_script.text(), path.read_text()), ('Stop waiting', nodes.STARTER))
            self.assertIn('recording', page.detail.text())
        self.session.changed.emit(self.session.data)
        self.saved()
        self.assertEqual(path.read_text(), BANG)

    def test_an_edit_or_the_button_ends_the_waiting(self):
        page = self.open(step=dict(type='file', name='10-tidy.py'))
        path = self.presets / 'notes' / '10-tidy.py'
        for end in (lambda: self.write(nodes.FUNCTION + '# b\n'), page.save_script.click):
            self.write(nodes.FUNCTION + '# a\n')
            with chain.scripts_in_use(self.home):
                page.save_script.click()
                self.wait(lambda: page.waiting)
                end()
                self.assertIsNone(page.waiting)
            self.session.changed.emit(self.session.data)
            page.try_again()
            self.app.processEvents()
            self.assertEqual((page.saving, page.dirty, path.read_text()), (False, True, nodes.STARTER))

    def test_a_version_from_elsewhere_is_shown_and_never_overwritten_unseen(self):
        page = self.open(step=dict(type='file', name='10-tidy.py'))
        path = self.presets / 'notes' / '10-tidy.py'
        path.write_text(BANG)
        self.write(nodes.FUNCTION + '# mine\n')
        page.save_script.click()
        self.wait(lambda: isinstance(self.shell.current, Differences))
        self.assertIn('-    return text + "!"', self.shell.current.text.toPlainText())
        self.assertIn('+# mine', self.shell.current.text.toPlainText())
        self.check_sight(self.shell.current.initial, self.shell.current.take_theirs, self.shell.current.keep_mine)
        self.shell.current.keep_mine.click()
        self.assertIs(self.shell.current, page)
        self.assertEqual((path.read_text(), page.dirty), (BANG, True))
        self.settle()
        page.save_script.click()
        self.saved()
        self.assertIn('# mine', path.read_text())
        path.write_text(BANG)
        self.write(nodes.FUNCTION + '# again\n')
        page.save_script.click()
        self.wait(lambda: isinstance(self.shell.current, Differences))
        self.shell.current.take_theirs.click()
        self.settle()
        self.assertIn('text + "!"', page.code.text())
        self.assertFalse(page.dirty)

    def test_a_script_that_was_deleted_elsewhere_can_be_kept_without_a_second_step(self):
        for step, path in ((dict(type='file', name='10-tidy.py'), self.presets / 'notes' / '10-tidy.py'),
                           (dict(type='preset', name='names.py'), self.presets / 'names.py')):
            with self.subTest(path=path.name):
                page = self.open(step=step)
                steps = self.steps.draft.steps
                self.write(nodes.FUNCTION + '# mine\n')
                path.unlink()
                page.save_script.click()
                self.wait(lambda: isinstance(self.shell.current, Differences))
                self.assertTrue(self.shell.current.take_theirs.isHidden())
                self.shell.current.keep_mine.click()
                self.assertTrue(page.dirty and not path.exists())
                self.settle()
                page.save_script.click()
                self.wait(lambda: self.steps.told)
                self.saved()
                self.assertIn('# mine', path.read_text())
                self.assertEqual((self.steps.draft.steps, chain.load(self.home, 'notes')['stages']), (steps, steps))
                while self.shell.current is not self.steps:
                    self.shell.back()

    def test_a_pipeline_that_changed_elsewhere_is_reported_and_not_changed(self):
        page = self.open()
        chain.save(self.home, 'notes', self.steps.draft.doc['revision'], [dict(type='trim')])
        page.name.setText('late')
        page.save_script.click()
        self.wait(lambda: self.steps.told)
        self.assertEqual(self.steps.told, [(dict(type='file', name='late.py'), True, True)])
        self.assertTrue((self.presets / 'notes' / 'late.py').exists())
        self.assertEqual(chain.load(self.home, 'notes')['stages'], [dict(type='trim')])

    def test_the_window_stays_until_a_save_has_ended(self):
        page = self.open(step=dict(type='file', name='10-tidy.py'))
        self.write(nodes.FUNCTION + '# a\n')
        release, save = threading.Event(), gallery.save

        def slow(*arguments, **options):
            release.wait(3)
            return save(*arguments, **options)

        with patch.object(gallery, 'save', side_effect=slow):
            page.save_script.click()
            self.wait(lambda: page.saving)
            self.shell.back()
            self.assertIs(self.shell.current, page)
            self.write(nodes.FUNCTION + '# a and more\n')  # Typing on is possible, and is not part of this save.
            release.set()
            self.saved()
        self.assertTrue((self.presets / 'notes' / '10-tidy.py').read_text().count('# a\n'))
        self.assertTrue(page.dirty)
        self.shell.back()
        self.assertTrue(page.departed and page.code.is_disposed)

    def test_differences_of_line_endings_alone_are_named(self):
        self.assertEqual(compare('a\r\n', 'a\n'), 'Only the line endings differ.')
