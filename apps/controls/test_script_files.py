"""Whose a script is, and saving and trying it, on a made-up library. No Qt, provider or recorder."""
from pathlib import Path
from tempfile import TemporaryDirectory
from threading import Event
import unittest
from unittest.mock import patch

from . import script_files
from .script_files import LINKED, OTHER, OWN, USED, make_change
from ..filter_studio import nodes
from ...core import paths
from ...core.signin import keys
from ...post.catalog_fixture import listed
from ...service.pipeline import Home
from ...shape.filters import chain, gallery, source_files
from ...shape.filters.studio_fixture import populate

UPPER = nodes.STARTER.replace('return text', 'return text.upper()')


def build_library(root):
    """The shared fixture, and `notes` with a script of its own that also runs the shared names.py."""
    home = Home(Path(root) / 'config')
    populate(home)
    gallery.create_script(home, 'names.py', UPPER)
    for name, own in (('notes', '10-tidy.py'), ('other', None)):
        document = gallery.create(home, name)
        order = [dict(type='file', name=own)] * bool(own) + [dict(type='preset', name='names.py')]
        gallery.save(home, name, document['stamp'], order, [make_change(own, None, nodes.STARTER)] if own else [],
                     native=True, references=document['references'])
    return home


class LibraryCase(unittest.TestCase):
    def setUp(self):
        self.home = build_library(self.enterContext(TemporaryDirectory()))
        self.presets = self.home.presets
        listed(self)

    def look(self, pipeline='notes', steps=None):
        return script_files.survey(self.home, pipeline, steps)


class SurveyTests(LibraryCase):
    def test_each_file_tells_whose_it_is_and_whom_a_change_reaches(self):
        survey = self.look()
        own, shared = survey.find(('notes', '10-tidy.py')), survey.find(('names.py', 'names.py'))
        self.assertEqual((own.group, own.steps, own.path), (OWN, (1,), 'presets/notes/10-tidy.py'))
        self.assertEqual((own.tell_owner(), own.tell_reach()), ('Belongs to notes', 'Only this pipeline uses it.'))
        self.assertEqual((shared.group, shared.steps, shared.path), (USED, (2,), 'presets/names.py'))
        self.assertEqual(shared.tell_reach(), 'Used by notes and other.')
        self.assertEqual((own.stage, shared.stage), (dict(type='file', name='10-tidy.py'), dict(type='preset', name='names.py')))
        self.assertEqual(survey.find(('shared.py', 'shared.py')).tell_role(), 'not used yet')
        self.assertIsNone(survey.find(('disguised.py', 'disguised.py')))  # A shell script, whatever its name says.

    def test_files_of_a_linked_pipeline_come_with_their_prompt_and_the_step_that_leads_there(self):
        survey = self.look('parent')
        script, prompt = (survey.find(('cleanup-haiku', name)) for name in ('10-cleanup.py', 'system-prompt.md'))
        self.assertEqual((script.group, script.steps, script.prompt), (LINKED, (1,), prompt.name))
        self.assertTrue(script.active and prompt.active)
        self.assertEqual((script.stage, script.can_be_step), (dict(type='preset', name='cleanup-haiku'), False))
        self.assertIs(survey.find_script(prompt), script)
        self.assertIs(survey.find_step(dict(type='preset', name='cleanup-haiku')), script)
        self.assertIn('next recording', prompt.tell_reach())
        self.assertEqual(script.model['model'], 'claude-haiku-5-5')

    def test_steps_of_the_draft_count_and_not_those_on_disk(self):
        survey = self.look(steps=[dict(type='trim'), dict(type='preset', name='names.py'), dict(type='preset', name='names.py')])
        self.assertEqual(survey.find(('names.py', 'names.py')).tell_role(), 'steps 2, 3')
        self.assertEqual(survey.find(('notes', '10-tidy.py')).tell_role(), 'not a step')

    def test_links_in_a_circle_and_pipelines_that_are_gone(self):
        chain.manifest(self.presets / 'broken').write_text('{"version": 1, "stages": [{"type": "preset", "name": "notes"}]}')
        chain.manifest(self.presets / 'notes').write_text('{"version": 1, "stages": [{"type": "preset", "name": "broken"}]}')
        self.assertEqual(self.look().find(('notes', '10-tidy.py')).tell_role(), 'not a step')
        gone = self.look('nothing')
        self.assertEqual((gone.document, gone.has_folder), (None, False))
        self.assertEqual({file.group for file in gone.files}, {OTHER})

    def test_a_missing_prompt_is_listed_so_that_it_can_be_written(self):
        prompt = self.look().find(('shared.py', 'shared.md'))
        self.assertEqual((prompt.exists, prompt.tell_role(), prompt.readers), (False, 'missing prompt', ('shared.py',)))
        self.assertIsNone(script_files.read(self.home, prompt))
        saved = script_files.save(self.home, self.look(), 'shared.py', [make_change('shared.md', None, 'Be brief.')])
        self.assertEqual(saved.kind, 'saved')
        self.assertTrue(saved.survey.find(prompt.key).exists)

    def test_what_cannot_be_edited_is_listed_with_the_reason(self):
        (self.presets / 'notes' / 'data.csv').write_text('1')
        file = self.look().find(('notes', 'data.csv'))
        self.assertEqual((file.editable, file.tell_role()), (False, 'not a script or prompt'))

    def test_joining_names(self):
        for names, told in (([], ''), ('a', 'a'), ('ab', 'a and b'), ('abc', 'a, b and c'), ('abcdef', 'a, b, c and 3 more')):
            self.assertEqual(script_files.join_names(names), told)


class SavingTests(LibraryCase):
    def test_someone_elses_change_only_matters_when_it_concerns_this_file(self):
        seen, path = self.look(), self.presets / 'notes' / '10-tidy.py'
        (self.presets / 'names.py').write_text(nodes.STARTER)  # Another file, with the same users.
        change = make_change(path.name, nodes.STARTER, UPPER)
        saved = script_files.save(self.home, seen, 'notes', [change], known=seen.document)
        self.assertEqual((saved.kind, path.read_text()), ('saved', UPPER))
        self.assertTrue(saved.changed)  # Which the timeline has to hear all the same.
        path.write_text(nodes.STARTER + '# theirs\n')
        outcome = script_files.save(self.home, saved.survey, 'notes', [make_change(path.name, UPPER, nodes.STARTER)])
        self.assertEqual((outcome.kind, outcome.theirs), ('changed', {path.name: nodes.STARTER + '# theirs\n'}))
        self.assertTrue(path.read_text().endswith('# theirs\n'))

    def test_new_users_of_a_shared_script_are_shown_before_it_is_saved(self):
        seen = self.look()
        document = gallery.document(self.home, 'empty')
        gallery.save(self.home, 'empty', document['stamp'], [dict(type='preset', name='names.py')], [], native=True,
                     references=document['references'])
        outcome = script_files.save(self.home, seen, 'names.py', [make_change('names.py', UPPER, nodes.STARTER)])
        self.assertEqual((outcome.kind, outcome.theirs), ('changed', {}))
        self.assertEqual((self.presets / 'names.py').read_text(), UPPER)
        self.assertEqual(outcome.survey.find(('names.py', 'names.py')).users, ('empty', 'notes', 'other'))

    def test_a_recording_that_holds_the_files_makes_it_wait(self):
        change = make_change('10-tidy.py', nodes.STARTER, UPPER)
        with chain.scripts_in_use(self.home):
            self.assertEqual(script_files.save(self.home, self.look(), 'notes', [change]).kind, 'busy')
        self.assertEqual(script_files.save(self.home, self.look(), 'notes', [change]).kind, 'saved')

    def test_a_new_script_never_starts_running_by_itself_or_replaces_another(self):
        legacy = self.presets / 'legacy'
        legacy.mkdir()
        (legacy / '10-first.py').write_text(nodes.STARTER)
        (legacy / '10-first.py').chmod(0o700)
        outcome = script_files.create(self.home, self.look('legacy'), '20-new.py', UPPER, shared=False)
        self.assertEqual([step['name'] for step in outcome.survey.document['stages']], ['10-first.py'])
        with self.assertRaisesRegex(ValueError, 'already exists'):
            script_files.create(self.home, self.look('legacy'), '20-new.py', nodes.STARTER, shared=False)
        with self.assertRaises(OSError):
            script_files.create(self.home, self.look(), 'names.py', nodes.STARTER, shared=True)
        self.assertEqual((legacy / '20-new.py').read_text(), UPPER)
        self.assertEqual((self.presets / 'names.py').read_text(), UPPER)

    def test_a_shared_script_and_its_prompt_are_copied_together(self):
        script_files.save(self.home, self.look(), 'shared.py', [make_change('shared.md', None, 'Be brief.')])
        survey = self.look()
        source = (self.presets / 'shared.py').read_text()
        edited = source_files.configure(source, {'effort': 'high'})
        script_files.duplicate(self.home, survey, survey.find(('shared.py', 'shared.py')), 'brief.py',
                               [make_change('shared.py', source, edited)])
        self.assertEqual((self.presets / 'brief.py').read_text(), edited)
        self.assertEqual((self.presets / 'brief.md').read_text(), 'Be brief.')
        self.assertEqual((self.presets / 'shared.py').read_text(), source)


class TextTests(unittest.TestCase):
    def test_only_the_plain_wrapper_is_hidden(self):
        self.assertEqual(script_files.unwrap(nodes.STARTER), nodes.FUNCTION)
        self.assertEqual(script_files.wrap(nodes.FUNCTION), nodes.STARTER)
        whole = '#!/usr/bin/env python3\nprint(1)\n'
        self.assertEqual((script_files.unwrap(whole), script_files.wrap(whole)), (whole, whole))
        with self.assertRaisesRegex(ValueError, 'transform'):
            script_files.wrap('print(1)\n')

    def test_mistakes_have_a_place(self):
        self.assertIsNone(script_files.find_mistake('x = 1'))
        self.assertEqual(script_files.find_mistake('x = 1\ndef broken(')[0], 1)
        self.assertIsNotNone(script_files.find_mistake('x = "\0"'))

    def test_settings_that_need_another_one_bring_it_along(self):
        listed(self)  # The provider's list is what says that Opus refuses "disabled".
        source = source_files.configure(HAIKU, {'effort': 'low', 'thinking': 'disabled'})
        changed, remark = script_files.configure(source, {'model': 'claude-opus-5-6'})
        self.assertEqual(source_files.model_info(changed)['thinking'], 'adaptive')
        self.assertIn('Adaptive', remark)
        self.assertEqual(script_files.configure(source, {'effort': 'high'})[1], '')
        with self.assertRaises(ValueError):
            script_files.configure(source, {'model': 'gpt-6-luna'})


HAIKU = (Path(source_files.__file__).with_name('examples') / 'presets/cleanup-haiku/10-cleanup.py').read_text()


class TryingTests(LibraryCase):
    def attempt(self, file, changes=(), sample='blue', survey=None):
        found = (survey or self.look()).find(file) if isinstance(file, tuple) else file
        return script_files.attempt(self.home, found, list(changes), sample, Event())

    def test_the_draft_is_tried_and_not_the_saved_script_or_the_other_steps(self):
        self.assertEqual(self.attempt(('names.py', 'names.py'))['output'], 'BLUE')
        change = make_change('10-tidy.py', nodes.STARTER, nodes.STARTER.replace('return text', 'return text + "!"'))
        result = self.attempt(('notes', '10-tidy.py'), [change])
        self.assertEqual((result['outcome'], result['output']), ('ok', 'blue!'))
        self.assertEqual((self.presets / 'notes' / '10-tidy.py').read_text(), nodes.STARTER)

    def test_scripts_that_are_not_saved_yet(self):
        for shared, name in ((False, 'new.py'), (True, 'new.py')):
            file = script_files.ScriptFile('notes', name, 'python', OTHER if shared else OWN, in_folder=not shared, exists=False)
            self.assertEqual(self.attempt(file, [make_change(name, None, UPPER)])['output'], 'BLUE')
            empty = nodes.STARTER.replace('return text', 'return " "')
            self.assertEqual(self.attempt(file, [make_change(name, None, empty)])['reason'], 'No text returned')
            failing = nodes.STARTER.replace('return text', 'raise ValueError("oops")')
            result = self.attempt(file, [make_change(name, None, failing)])
            self.assertEqual(result['outcome'], 'failed')
            self.assertIn('oops', result['reason'])
        self.assertFalse((self.presets / 'new.py').exists() or (self.presets / 'notes' / 'new.py').exists())

    def test_a_script_that_calls_a_model_does_not_run(self):
        with patch.object(nodes, '_try', side_effect=AssertionError('It must not run')):
            result = self.attempt(('cleanup-haiku', '10-cleanup.py'), survey=self.look('parent'))
        self.assertEqual(result['outcome'], 'skipped')
        self.assertIn('Anthropic', result['reason'])

    def request(self, prompts=None, source=None):
        script = self.look('parent').find(('cleanup-haiku', '10-cleanup.py'))
        return script_files.build_request(self.home, script, source, prompts or {}, '  um, the blue folder ')

    def test_a_real_test_needs_the_right_settings_and_a_key(self):
        with self.assertRaisesRegex(ValueError, 'other settings'):
            self.request()
        self.enterContext(patch.object(paths, 'settings_folder', return_value=self.home.root))
        with patch.object(keys, 'availability', return_value={'anthropic': 'not set', 'openai': 'stored'}), \
                self.assertRaisesRegex(ValueError, 'gruve keys set anthropic'):
            self.request()

    def test_a_request_has_the_drafts_and_nothing_else(self):
        self.enterContext(patch.object(paths, 'settings_folder', return_value=self.home.root))
        self.enterContext(patch.object(keys, 'availability', return_value={'anthropic': 'stored'}))
        saved = (self.presets / 'cleanup-haiku' / 'system-prompt.md').read_text()
        request = self.request()
        self.assertEqual((request.model, request.prompt, request.sample), ('claude-haiku-5-5', saved, 'um, the blue folder'))
        source, _ = script_files.configure(HAIKU, {'model': 'claude-opus-5-6'})
        request = self.request({'system-prompt.md': 'Draft.'}, source)
        self.assertEqual((request.model, request.thinking, request.prompt), ('claude-opus-5-6', 'adaptive', 'Draft.'))
        with self.assertRaisesRegex(ValueError, 'recognizes'):
            self.request(source=nodes.STARTER)
