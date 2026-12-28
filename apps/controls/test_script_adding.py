"""Adding scripts from the page: new ones and copies."""
from .script_testing import ScriptPageCase
from PySide6.QtCore import Qt
from PySide6.QtTest import QTest

from .test_script_files import UPPER
from ..filter_studio import nodes
from ...shape.filters import chain

BANG = nodes.STARTER.replace('return text', 'return text + "!"')


class NewScriptTests(ScriptPageCase):
    def test_a_new_script_goes_into_the_pipeline_and_becomes_a_step(self):
        page = self.open()
        self.assertEqual(page.code.text(), nodes.FUNCTION)
        self.assertFalse(page.dirty)
        page.save_script.click()
        self.wait(lambda: not page.saving)
        self.assertIn('name', self.shell.footer.text())
        page.name.setText('20-loud')
        self.write(nodes.FUNCTION.replace('return text', 'return text.upper()'))
        self.assertIn('presets/notes', page.detail.text())
        QTest.keyClick(page.code.surface, Qt.Key_S, Qt.ControlModifier)
        self.wait(lambda: self.shell.current is self.steps)
        step = dict(type='file', name='20-loud.py')
        self.assertEqual((self.presets / 'notes' / '20-loud.py').read_text(), UPPER)
        self.assertEqual(self.steps.told, [(step, False, True)])
        self.assertEqual(self.steps.draft.steps[-1], step)
        self.assertNotIn(step, chain.load(self.home, 'notes')['stages'])  # The timeline saves the order.
        self.assertIn('Save the pipeline', self.shell.footer.text())

    def test_a_new_script_can_be_shared_and_only_saved(self):
        page = self.open()
        page.name.setText('loud.py')
        page.place.setCurrentIndex(page.place.findData('other'))
        page.place.activated.emit(1)
        page.save_only.click()
        self.saved()
        self.assertIs(self.shell.current, page)
        self.assertEqual((self.presets / 'loud.py').read_text(), nodes.STARTER)
        self.assertEqual(self.steps.told, [(dict(type='preset', name='loud.py'), False, False)])
        self.assertEqual((page.heading.text(), page.dirty), ('loud.py', False))
        page.add_step.click()
        self.assertIs(self.shell.current, self.steps)
        self.assertEqual(self.steps.draft.steps[-1], dict(type='preset', name='loud.py'))

    def test_names_that_are_taken_or_impossible_lose_nothing(self):
        page = self.open()
        for name in ('10-tidy', '../out', '.hidden'):
            page.name.setText(name)
            page.save_script.click()
            self.wait(lambda: not page.saving)
            self.assertRegex(self.shell.footer.text(), 'already exists|file name')
            self.assertTrue(page.current.is_new_script)
        self.assertEqual((self.presets / 'notes' / '10-tidy.py').read_text(), nodes.STARTER)

    def test_a_copy_of_a_shared_script_takes_its_place_here(self):
        page = self.open(step=dict(type='preset', name='names.py'))
        self.write(nodes.FUNCTION)
        page.clone.click()
        self.wait(lambda: page.name.isVisible())
        self.settle()
        self.assertEqual((page.name.text(), page.save_script.text()), ('names-copy.py', 'Save and use it here'))
        page.save_script.click()
        self.wait(lambda: self.shell.current is self.steps)
        self.assertEqual(self.steps.draft.steps, [dict(type='file', name='10-tidy.py'), dict(type='file', name='names-copy.py')])
        self.assertEqual((self.presets / 'names.py').read_text(), UPPER)
        self.assertEqual((self.presets / 'notes' / 'names-copy.py').read_text(), nodes.STARTER)

    def test_a_new_script_waits_while_another_file_is_looked_at(self):
        page = self.open()
        page.name.setText('draft')
        self.write('def transform(text):\n    return "mine"\n')
        self.choose('names.py', 'names.py')
        self.assertFalse(page.name.isVisible())
        page.start_new()
        self.settle()
        self.assertEqual((page.name.text(), 'mine' in page.code.text()), ('draft', True))

    def test_a_copy_asks_before_it_replaces_a_new_script_that_was_started(self):
        page = self.open()
        self.write(nodes.FUNCTION + '# started\n')
        self.choose('names.py', 'names.py')
        self.confirmed.return_value = False
        page.clone.click()
        self.settle()
        self.assertEqual(page.current.file.name, 'names.py')
        page.start_new()
        self.settle()
        self.assertIn('# started', page.code.text())
        self.choose('names.py', 'names.py')
        self.confirmed.return_value = True
        page.clone.click()
        self.wait(lambda: page.current.is_new_script)
        self.assertNotIn('# started', page.code.text())

    def test_a_copy_can_be_saved_when_the_pipeline_can_no_longer_be_read(self):
        page = self.open(step=dict(type='file', name='10-tidy.py'))
        page.clone.click()
        self.wait(lambda: page.name.isVisible())
        chain.manifest(self.presets / 'notes').write_text('invalid')
        page.save_script.click()
        self.wait(lambda: not page.saving)
        self.assertTrue(page.current.is_new_script)
        page.place.setCurrentIndex(page.place.findData('other'))
        page.place.activated.emit(1)
        page.save_only.click()
        self.saved()
        self.assertEqual((self.presets / '10-tidy-copy.py').read_text(), nodes.STARTER)
        self.assertEqual(self.steps.told, [(dict(type='preset', name='10-tidy-copy.py'), True, False)])
