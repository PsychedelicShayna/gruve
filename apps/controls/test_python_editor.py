"""Which script or prompt the page shows, and editing it with its real editor."""
import unittest
from unittest.mock import patch

from .script_testing import ScriptPageCase
from PySide6.QtCore import Qt
from PySide6.QtTest import QTest

from .test_script_files import UPPER
from ..editor.language_server import LanguageServer
from ..filter_studio import nodes
from ...post.catalog_fixture import LISTED
from ...shape.filters import gallery


class OwnershipTests(ScriptPageCase):
    def test_the_script_of_a_step_opens_and_tells_whose_it_is(self):
        page = self.open(step=dict(type='file', name='10-tidy.py'))
        self.assertEqual((page.heading.text(), page.code.text()), ('10-tidy.py', nodes.FUNCTION))
        self.assertIn('presets/notes/10-tidy.py', page.detail.text())
        self.assertIn('Only this pipeline uses it', page.detail.text())
        self.assertFalse(page.dirty or page.save_script.isEnabled())
        self.choose('names.py', 'names.py')
        self.assertIn('Shared by all pipelines. Used by notes and other.', page.detail.text())
        self.assertEqual(page.save_script.text(), 'Save for all 2')
        listed = [page.files.rows.item(row).text() for row in range(page.files.rows.count())]
        self.assertEqual(listed[:4], ['IN THIS PIPELINE', '10-tidy.py', 'SHARED, USED HERE', 'names.py'])

    def test_scripts_and_prompts_of_a_linked_pipeline_can_be_edited_from_here(self):
        page = self.open('parent', dict(type='preset', name='cleanup-haiku'))
        self.assertEqual(page.current.file.key, ('cleanup-haiku', '10-cleanup.py'))
        self.assertIn('is linked here', page.detail.text())
        self.assertIn('next recording', page.detail.text())
        self.assertFalse(page.add_step.isVisible())
        page.form.prompt.click()
        self.wait(lambda: page.current.file.name == 'system-prompt.md')
        self.write('Be brief.')
        page.save_script.click()
        self.saved()
        self.assertEqual((self.presets / 'cleanup-haiku' / 'system-prompt.md').read_text(), 'Be brief.\n')
        self.assertEqual(self.steps.told, [(None, False, False)])

    def test_the_ways_in_that_other_pages_use(self):
        page = self.open('cleanup-luna', filename='system-prompt.md')
        self.assertEqual(page.current.file.key, ('cleanup-luna', 'system-prompt.md'))
        self.shell.back()
        page = self.open_page(self.steps, file=('names.py', 'names.py'))
        self.assertEqual(page.current.file.key, ('names.py', 'names.py'))
        self.shell.back()
        page = self.open_page(None, file=('names.py', 'names.py'))
        self.assertFalse(page.add_step.isVisible() or page.save_only.isVisible())
        self.write(nodes.FUNCTION)
        page.save()
        self.saved()
        self.assertEqual((self.presets / 'names.py').read_text(), nodes.STARTER)
        self.shell.back()
        page = self.open_page(self.steps, file=('notes', 'gone.py'))
        self.assertTrue(page.current.is_new_script)
        self.assertIn('no longer there', self.shell.footer.text())

    def test_the_buttons_stay_in_sight_on_every_screen(self):
        page = self.open('parent', file=('cleanup-haiku', '10-cleanup.py'))  # The longest text about its owner.
        self.check_sight(page.save_script, page.clone, page.insert_button, page.vim)
        page.start_new()
        self.settle()
        self.check_sight(page.save_script, page.save_only, page.insert_button, page.vim)

    def test_the_list_finds_files_and_becomes_a_menu_in_a_narrow_window(self):
        page = self.open()
        page.find()
        self.assertFalse(page.files.isVisible())  # This screen is 800 pixels wide.
        self.assertTrue(page.picker.isVisible())
        page.picker.hidePopup()
        page.files.search.setText('names')
        page.files.search.returnPressed.emit()
        self.wait(lambda: page.current.file.name == 'names.py')
        self.assertEqual(page.picker.currentData().key, ('names.py', 'names.py'))


class EditingTests(ScriptPageCase):
    def test_vim_edits_and_saves_without_leaving(self):
        page = self.open(step=dict(type='file', name='10-tidy.py'))
        if not page.code.vim:
            self.skipTest(page.code.vim_problem)
        self.type('jA.upper()<Esc>')
        self.assertTrue(page.dirty)
        self.assertEqual(page.badge.text(), 'Edited')
        self.type(':w<CR>')
        self.wait(lambda: self.steps.told)
        self.saved()
        self.assertEqual((self.presets / 'notes' / '10-tidy.py').read_text(), UPPER)
        self.assertEqual(self.steps.told, [(dict(type='file', name='10-tidy.py'), False, False)])
        self.assertIs(self.shell.current, page)
        self.assertFalse(page.dirty or self.steps.draft.dirty)
        self.type('u')
        self.assertTrue(page.dirty)
        self.type(':q<CR>')
        self.wait(lambda: self.shell.current is self.steps)
        self.confirmed.assert_called_once()

    def test_write_and_quit_and_quit_without_saving(self):
        page = self.open(step=dict(type='file', name='10-tidy.py'))
        if not page.code.vim:
            self.skipTest(page.code.vim_problem)
        self.type('Go# kept<Esc>:wq<CR>')
        self.wait(lambda: self.shell.current is self.steps)
        self.assertTrue(gallery.read(self.home, 'notes', '10-tidy.py')['source'].rstrip().endswith('sys.stdin.read()))'))
        self.assertIn('# kept', gallery.read(self.home, 'notes', '10-tidy.py')['source'])
        self.open_page(self.steps, dict(type='file', name='10-tidy.py'))
        self.type('dd:q!<CR>')
        self.wait(lambda: self.shell.current is self.steps)
        self.confirmed.assert_not_called()
        self.assertIn('# kept', gallery.read(self.home, 'notes', '10-tidy.py')['source'])

    def test_keys_of_the_window_do_not_take_those_of_vim(self):
        page = self.open(step=dict(type='file', name='10-tidy.py'))
        if not page.code.vim:
            self.skipTest(page.code.vim_problem)
        self.type('A one two<C-w><Esc>')
        self.assertTrue(page.code.text().split('\n')[0].endswith(' one '))
        self.assertIs(self.shell.current, page)
        QTest.keyClick(page.code.surface, Qt.Key_S, Qt.ControlModifier)
        self.wait(lambda: self.shell.footer.text().startswith('10-tidy.py, line '))
        self.assertFalse(page.saving)

    def test_a_prompt_and_its_script_are_saved_together(self):
        page = self.open('cleanup-haiku', filename='system-prompt.md')
        self.write('Be brief.')
        self.assertTrue(page.form_panel.isVisible())
        page.form.effort.setCurrentIndex(page.form.effort.findData('high'))
        page.form.effort.activated.emit(0)
        self.wait(lambda: len(page.edited) == 2)
        self.assertEqual(page.badge.text(), '2 files edited')
        self.choose('cleanup-haiku', '10-cleanup.py')
        self.assertIn("effort='high'", page.code.text())
        with patch.object(gallery, 'save', side_effect=gallery.save) as save:
            page.save_script.click()
            self.saved()
            save.assert_called_once()
        self.assertEqual((self.presets / 'cleanup-haiku' / 'system-prompt.md').read_text(), 'Be brief.\n')
        self.assertIn("effort='high'", (self.presets / 'cleanup-haiku' / '10-cleanup.py').read_text())
        self.assertFalse(page.dirty)

    def test_mistakes_are_shown_where_they_are_and_nothing_is_written(self):
        page = self.open(step=dict(type='file', name='10-tidy.py'))
        self.write('def transform(text):\n    return text\nx = (\n')
        page.save_script.click()
        self.wait(lambda: not page.saving)
        self.assertIn('line 3', self.shell.footer.text())
        self.settle()
        self.assertEqual(page.code.surface.find_caret_place()[0], 2)
        self.write('print(1)\n')
        page.save_script.click()
        self.wait(lambda: not page.saving)
        self.assertIn('transform', self.shell.footer.text())
        self.assertTrue(page.dirty)
        self.assertEqual((self.presets / 'notes' / '10-tidy.py').read_text(), nodes.STARTER)

    def test_unusual_characters_come_back_exactly(self):
        path = self.presets / 'notes' / '10-tidy.py'
        source = '#!/usr/bin/env python3\nvalue = """x\u2028y\u2029🪐\u00a0z"""\n'
        path.write_text(source)
        page = self.open(step=dict(type='file', name=path.name))
        self.write(source + '# more\n')
        page.save_script.click()
        self.saved()
        self.assertEqual(path.read_text(), source + '# more\n')

    def test_line_endings_of_windows_stay(self):
        path = self.presets / 'cleanup-haiku' / 'system-prompt.md'
        path.write_bytes(b'Fix it.\r\nKeep it.\r\n')
        page = self.open('cleanup-haiku', filename=path.name)
        self.type('xGoEnd it.<Esc>')
        page.save_script.click()
        self.saved()
        self.assertEqual(path.read_bytes(), b'ix it.\r\nKeep it.\r\nEnd it.\r\n')

    def test_the_form_offers_the_saved_list_and_asks_for_a_fresh_one_when_the_list_is_opened(self):
        page = self.open('cleanup-haiku', dict(type='file', name='10-cleanup.py'))
        form = page.form
        names = [form.model.itemText(i) for i in range(form.model.count())]
        self.assertEqual(names[0], 'claude-haiku-5-5')  # The model in the script, then the list, newest first.
        self.assertEqual(names[1:3], ['claude-sonnet-5-6', 'claude-opus-5-6'])
        self.assertEqual(len(names), len(LISTED['anthropic']))
        self.assertEqual([form.effort.itemData(i) for i in range(form.effort.count())], ['low', 'medium', 'high', 'xhigh', 'max'])
        self.assertEqual([form.speed.itemText(i) for i in range(form.speed.count())], ['Off', 'Adaptive'])
        self.asked.assert_not_called()  # Opening a script sends nothing.
        form.model.showPopup()
        self.asked.assert_called_once_with('anthropic')
        form.model.hidePopup()
        self.lists.side_effect = lambda provider: ([], None)
        form.model.setEditText('claude-so')
        form.lister.listed.emit('anthropic', 'No Anthropic key is saved', 'Add one with: gruve keys set anthropic')
        self.assertEqual((form.model.count(), form.model.currentText()), (1, 'claude-so'))
        self.assertEqual(form.effort.count(), 7)
        self.assertIn('No Anthropic key is saved, so there is no list.', form.told.text())

    def test_another_model_can_be_undone_in_the_text(self):
        page = self.open('cleanup-haiku', dict(type='file', name='10-cleanup.py'))
        before = page.code.text()
        page.form.model.setEditText('claude-opus-5-6')
        page.form.model.lineEdit().editingFinished.emit()
        self.wait(lambda: "model='claude-opus-5-6'" in page.code.text())
        self.assertIn("thinking='adaptive'", page.code.text())
        self.assertIn('Adaptive', page.form.told.text())
        page.code.undo()
        self.wait(lambda: page.code.text() == before)
        self.wait(lambda: page.form.model.currentText() == 'claude-haiku-5-5')
        page.form.model.setEditText('gpt-6-luna')
        page.form.model.lineEdit().editingFinished.emit()
        self.wait(lambda: 'valid model' in page.form.told.text())
        self.assertEqual(page.code.text(), before)

    def test_leaving_asks_about_every_edited_file(self):
        page = self.open(step=dict(type='file', name='10-tidy.py'))
        self.write(nodes.FUNCTION + '# a\n')
        self.choose('names.py', 'names.py')
        self.write(nodes.FUNCTION + '# b\n')
        self.confirmed.return_value = False
        self.shell.back()
        self.assertIs(self.shell.current, page)
        self.assertIn('10-tidy.py and names.py', self.confirmed.call_args.args[0])
        self.choose('notes', '10-tidy.py')
        self.assertTrue(page.code.text().endswith('# a\n'))
        self.assertTrue(page.code.modified)


@unittest.skipIf(LanguageServer().state == 'missing', 'Pyright is optional')
class CheckingTests(ScriptPageCase):
    checks = True

    def test_pyright_knows_the_function_that_cleanup_scripts_call(self):
        page = self.open('cleanup-haiku', dict(type='file', name='10-cleanup.py'))
        self.wait(lambda: page.code.checker.state == 'ready', 20)
        self.assertEqual(page.code.problems, [])
        self.write(page.code.text().replace('prompt=', 'promppt='))
        self.wait(lambda: page.code.problems, 20)
        self.assertIn('promppt', ' '.join(problem[2] for problem in page.code.problems))
        self.assertEqual(page.code.services.language_server.libraries.keys(), {
            'gruve/shape/filters/cleanup.py', 'gruve/post/__init__.py', 'gruve/post/diagram.py',
            'gruve/post/transcript.py', 'gruve/post/runtime.py',
            'gruve/post/conversation.py', 'gruve/post/endpoints.py', 'gruve/post/judges.py',
            'gruve/post/prompts.py', 'gruve/post/signature.py',
            'gruve/shape/filters/prelude.py', 'gruve/post/concurrent.py'})

    def test_pyright_resolves_the_post_processor_imports_used_by_cleanup(self):
        page = self.open('cleanup-haiku', dict(type='file', name='10-cleanup.py'))
        self.wait(lambda: page.code.checker.state == 'ready', 20)
        source = ('from gruve.post import Conversation, Effort, Transcript, endpoints, judges, prompt, race\n'
                  'from gruve.shape.filters.prelude import unwrap_transcript\n'
                  'async def process(said: Transcript) -> Transcript:\n'
                  '    chat = Conversation(system="Fix spelling.")\n'
                  '    chat.append_user(said.text or "")\n'
                  '    reply = await endpoints.OPENAI_RESPONSES.send(chat, model="gpt-6-luna", effort=Effort.LOW)\n'
                  '    return said.with_text(unwrap_transcript(reply.text))\n')
        self.write(source + 'does_not_exist()\n')
        self.wait(lambda: any('does_not_exist' in p[2] for p in page.code.problems), 20)
        self.assertFalse([p[2] for p in page.code.problems if 'does_not_exist' not in p[2]])
        self.write(source)
        self.wait(lambda: not page.code.problems, 20)
