"""The script page on top of the real timeline, which decides what becomes of a saved script."""
from .script_testing import ScriptPageCase
from .pipelines import Pipelines
from .timeline import Timeline
from ..filter_studio import nodes
from ...shape.filters import chain

TIDY, NAMES = dict(type='file', name='10-tidy.py'), dict(type='preset', name='names.py')


class TimelineTests(ScriptPageCase):
    def open_timeline(self, name='notes'):
        self.shell.open(Pipelines)
        self.shell.open(Timeline, name, self.shell.current)
        self.timeline = self.shell.current
        self.assertIsInstance(self.timeline, Timeline, self.shell.footer.text())
        self.wait(lambda: self.timeline.editable)
        return self.timeline

    def save_pipeline(self):
        self.wait(self.timeline.commit.isEnabled)
        self.timeline.save()
        self.wait(lambda: self.timeline.editable and not self.timeline.draft.dirty)

    def stages(self, name='notes'):
        return chain.load(self.home, name)['stages']

    def test_a_new_script_runs_once_the_pipeline_is_saved_too(self):
        timeline = self.open_timeline()
        timeline.python()
        page = self.use_page()
        page.name.setText('shout')
        self.write(nodes.FUNCTION.replace('return text', 'return text + "!"'))
        page.save_script.click()
        self.wait(lambda: self.shell.current is timeline)
        step = dict(type='file', name='shout.py')
        self.assertIn(step, timeline.draft.steps)
        self.assertEqual((self.stages(), timeline.compare.isHidden()), ([TIDY, NAMES], True))
        self.save_pipeline()
        self.assertIn(step, self.stages())

    def test_a_copy_takes_the_place_of_the_step_that_it_was_made_from(self):
        timeline = self.open_timeline()
        timeline.python(NAMES)
        page = self.use_page()
        page.clone.click()
        self.wait(lambda: page.current.is_new_script)
        page.name.setText('names-here')
        self.assertEqual(page.save_script.text(), 'Save and use it here')
        page.save_script.click()
        self.wait(lambda: self.shell.current is timeline)
        self.assertEqual(timeline.draft.steps, [TIDY, dict(type='file', name='names-here.py')])
        self.assertIn('Save the pipeline', self.shell.footer.text())

    def test_a_copy_leaves_the_step_alone_when_the_order_changed_elsewhere(self):
        timeline = self.open_timeline()
        timeline.python(NAMES)
        page = self.use_page()
        page.clone.click()
        self.wait(lambda: page.current.is_new_script)
        page.name.setText('names-here')
        chain.save(self.home, 'notes', timeline.draft.doc['revision'], [NAMES, TIDY])
        page.save_script.click()
        self.wait(lambda: self.shell.current is timeline)
        self.assertTrue((self.presets / 'notes' / 'names-here.py').exists())
        self.assertEqual((timeline.draft.steps, self.stages()), ([TIDY, NAMES], [NAMES, TIDY]))
        self.assertFalse(timeline.compare.isHidden())
        self.assertIn('Compare', self.shell.footer.text())

    def test_a_prompt_is_saved_while_the_order_is_still_a_draft(self):
        timeline = self.open_timeline('cleanup-haiku')
        timeline.add(dict(type='trim'))
        steps, path = timeline.draft.steps, self.presets / 'cleanup-haiku' / 'system-prompt.md'
        timeline.open_file('cleanup-haiku', path.name)
        page = self.use_page()
        self.write('Fix the spelling.\n')
        page.save_script.click()
        self.saved()
        self.assertEqual((self.shell.current, path.read_text()), (page, 'Fix the spelling.\n'))
        self.shell.back()
        self.assertEqual((timeline.draft.steps, timeline.draft.dirty), (steps, True))
        self.save_pipeline()
        self.assertTrue(timeline.compare.isHidden())
        self.assertEqual((self.stages('cleanup-haiku'), path.read_text()), (steps, 'Fix the spelling.\n'))

    def test_a_script_of_a_linked_pipeline_is_saved_from_the_one_that_uses_it(self):
        timeline = self.open_timeline('parent')
        timeline.open_file('cleanup-haiku', '10-cleanup.py')
        page = self.use_page()
        page.form.chosen.emit({'model': 'claude-opus-5-6'})
        self.wait(lambda: page.dirty)
        self.settle()
        page.save_script.click()
        self.saved()
        self.assertIn('claude-opus-5-6', (self.presets / 'cleanup-haiku' / '10-cleanup.py').read_text())
        self.shell.back()
        self.wait(lambda: timeline.editable)
        self.assertEqual((timeline.draft.dirty, timeline.compare.isHidden()), (False, True))

    def test_a_warning_of_the_timeline_is_not_covered_by_good_news(self):
        timeline = self.open_timeline()
        timeline.python()
        page = self.use_page()
        chain.save(self.home, 'notes', timeline.draft.doc['revision'], [dict(type='trim')])
        page.name.setText('late')
        page.save_script.click()
        self.wait(lambda: self.shell.current is timeline)
        self.assertIn('Compare', self.shell.footer.text())
        self.assertFalse(timeline.compare.isHidden())
        self.assertTrue((self.presets / 'notes' / 'late.py').exists())
        self.assertEqual(self.stages(), [dict(type='trim')])
