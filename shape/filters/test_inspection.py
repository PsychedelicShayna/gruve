"""Use only the scratch Studio library. Do not execute a user's script to inspect it."""
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

from . import gallery, inspection, source_files
from .studio_fixture import populate
from ...post.catalog_fixture import listed
from ...service import choices
from ...service.pipeline import Home


class InspectionTests(TestCase):
    def setUp(self):
        self.home = Home(Path(self.enterContext(TemporaryDirectory())))
        populate(self.home)
        self.folder = self.home.presets/'cleanup-haiku'
        self.script = self.folder/'10-cleanup.py'

    def test_catalog_and_review_identify_the_owner_and_actual_provider(self):
        rows = {item['name']:item for item in gallery.catalog(self.home)}
        self.assertTrue(rows['cleanup-haiku']['active'])
        self.assertFalse(rows['cleanup-luna']['active'])
        self.assertEqual(rows['cleanup-luna']['step_info'][0]['provider'], 'openai')
        expected = dict(name='cleanup-haiku/10-cleanup.py', kind='provider',
                        provider='anthropic', model='claude-haiku-5-5')
        self.assertEqual(rows['parent']['step_info'], [expected, dict(name='trim', kind='builtin')])
        review = choices.review(self.home, 'parent')
        self.assertEqual(review['step_info'], rows['parent']['step_info'])
        plan = self.home.resolve()
        self.assertEqual(plan.plan_revision, review['plan_revision'])
        self.assertEqual(rows['shared.py']['problems'], ['Missing or invalid prompt · shared.md'])
        self.assertEqual(rows['standalone']['kind'], 'pipeline')
        self.assertEqual(rows['standalone']['files'][0]['kind'], 'python')
        self.assertEqual(rows['disguised.py']['kind'], 'executable')
        self.assertEqual(rows['empty']['stages'], [])
        self.assertIn('missing', rows['broken']['problems'][0])
        self.assertEqual(rows['disguised.py']['step_info'][0]['kind'], 'custom')
        with self.assertRaises(ValueError):
            populate(self.home)

    def test_original_recording_keeps_its_identity_and_does_not_reinspect_on_each_update(self):
        inspection._adapter.cache_clear()
        with patch.object(source_files, 'model_info', wraps=source_files.model_info) as parse:
            plan = self.home.resolve()
            review = choices.review(self.home, 'parent')
            for _ in range(30):
                self.assertEqual(choices.describe(plan)['step_info'], review['step_info'])
            self.assertEqual(parse.call_count, 1)
            (self.folder/'system-prompt.md').write_text("Never include these instructions in status.")
            self.assertNotEqual(self.home.resolve().plan_revision, plan.plan_revision)
            self.script.write_text('#!/bin/sh\ncat\n')
            self.assertEqual(choices.review(self.home, 'parent')['step_info'][0]['kind'], 'custom')
            self.assertNotIn('Never include', repr(choices.describe(plan)))
            self.assertEqual(choices.describe(plan)['step_info'][0]['provider'], 'anthropic')

    def test_model_form_changes_only_marked_values_and_handles_utf8(self):
        source = self.script.read_text().replace('# The prompt asks', '# ✓ keep. The prompt asks')
        self.assertEqual(source_files.model_info(source), dict(provider='anthropic', model='claude-haiku-5-5',
                                                               effort='low', thinking='disabled'))
        edited = source_files.configure(source, {'model':'claude-test', 'effort':'medium'})
        self.assertIn("# ✓ keep", edited)
        self.assertIn('model="claude-test", effort=Effort.MEDIUM, thinking=Thinking.DISABLED', edited)
        self.assertEqual(source_files.model_info(edited), dict(provider='anthropic', model='claude-test',
            effort='medium', thinking='disabled'))
        for illegal in ({'model': 'not a model'}, {'effort':'arbitrary'}, {'provider':'openai'}, {'tier':'priority'}):
            with self.assertRaises(ValueError):
                source_files.configure(source, illegal)
        source = (self.home.presets/'cleanup-luna'/'10-cleanup.py').read_text()
        edited = source_files.configure(source, {'tier':'default', 'effort':'high'})
        self.assertEqual(source_files.model_info(edited)['tier'], 'default')
        # Settings may be written as the plain words as well.
        words = source.replace('Effort.LOW', '"low"').replace('Tier.PRIORITY', '"priority"')
        self.assertEqual(source_files.model_info(words), source_files.model_info(source))

    def test_source_is_not_classified_from_the_name_or_a_constant(self):
        known = self.script.read_text()
        self.assertTrue(source_files.model_info(known))
        for source in ("MODEL='claude-haiku-5-5'", known.replace('-> str:', '-> call():'),
                       known.replace('from gruve.post import', 'import extra\nfrom gruve.post import'), known + '\ndo_something()\n',
                       known.replace("effort=", "effort=Effort.LOW, effort="),
                       known.replace("Effort.LOW", "os.getenv('CLEANUP_EFFORT', 'low')"),
                       known.replace(", thinking=Thinking.DISABLED", ""),
                       known.replace("said.strip()", "said.upper()"),
                       known.replace("ANTHROPIC_MESSAGES", "CODEX_RESPONSES"),
                       known.replace('claude-haiku-5-5', 'not-a-public-model-slug')):
            self.assertIsNone(source_files.model_info(source))
            with self.assertRaises(ValueError):
                source_files.configure(source, {'effort':'low'})

    def test_timing_follows_actual_words_and_excludes_the_listener(self):
        for engine in ('segments-assemblyai', 'streaming/soniox/stt-rt-v6','streaming/openai/gpt-live-transcribe'):
            self.assertEqual(choices.timing(engine), 'While speaking')
        for engine in ('assemblyai','streaming/openai/whisper-1','local/nemotron-streaming-en-0.6b'):
            self.assertEqual(choices.timing(engine), 'After stop')
        self.assertEqual(choices.timing('parakeet-classic'), 'Unavailable')

    def test_a_cleaner_switched_by_hand_keeps_its_prompt_and_shows_the_new_provider(self):
        for folder, new, old_id, new_id, old_own, new_own in (
            ('cleanup-haiku', 'openai', 'claude-haiku-5-5', 'gpt-6-luna', 'thinking=Thinking.DISABLED', 'tier=Tier.DEFAULT'),
            ('cleanup-luna', 'anthropic', 'gpt-6-luna', 'claude-haiku-5-5', 'tier=Tier.PRIORITY', 'thinking=Thinking.ADAPTIVE')):
            path = self.home.presets/folder/'10-cleanup.py'
            source = path.read_text().replace(old_id, new_id).replace(old_own, new_own)
            source = source.replace('ANTHROPIC_MESSAGES', 'X').replace('OPENAI_RESPONSES', 'ANTHROPIC_MESSAGES').replace('X', 'OPENAI_RESPONSES')
            path.write_text(source.replace('Thinking, endpoints', 'Thinking, Tier, endpoints').replace('Tier, endpoints', 'Thinking, Tier, endpoints'))
            doc = gallery.document(self.home, folder)
            info = doc['entries'][0]['model']
            self.assertEqual((info["provider"], info["model"]), (new, new_id))
            self.assertEqual(choices.review(self.home, folder)['step_info'][0]['model'], new_id)
            prompt = path.with_name("system-prompt.md")
            with self.assertRaisesRegex(ValueError, "still needs"):
                gallery.save(self.home, folder, doc['stamp'], None,
                             [dict(name=prompt.name, original=prompt.read_text(), source=None)], native=True)

    def test_model_form_checks_the_combined_options_against_the_providers_list(self):
        listed(self)
        source = self.script.read_text()  # Haiku 5.5 at low effort with thinking disabled.
        for changes, reason in (({'model':'claude-opus-5-6'}, 'claude-opus-5-6 does not take thinking=Thinking.DISABLED. It takes Thinking.ADAPTIVE'),
                                ({'model':'claude-sonnet-5-5'}, 'It takes Thinking.ADAPTIVE'),
                                ({'effort':'none'}, 'It takes Effort.LOW, Effort.MEDIUM, Effort.HIGH, Effort.XHIGH or Effort.MAX'),
                                ({'effort':'minimal'}, 'It takes Effort.LOW'),
                                ({'model':'claude-opus-4-6', 'effort':'xhigh'}, 'It takes Effort.LOW, Effort.MEDIUM, Effort.HIGH or Effort.MAX'),
                                ({'model':'claude-haiku-4-5'}, 'claude-haiku-4-5 takes no effort setting'),
                                ({'thinking':'enabled'}, 'valid thinking')):
            with self.subTest(changes=changes), self.assertRaisesRegex(ValueError, reason):
                source_files.configure(source, changes)
        # The list does not say which efforts need which thinking, and it has no word on an unlisted model.
        for changes in ({'effort':'high'}, {'effort':'max'}, {'effort':'max', 'thinking':'adaptive'},
                        {'model':'claude-opus-5-6', 'thinking':'adaptive'}, {'model':'claude-mythos-5-2'},
                        {'model':'claude-opus-4-6', 'effort':'max'}):
            edited = source_files.configure(source, changes)
            self.assertLessEqual(changes.items(), source_files.model_info(edited).items())

    def test_without_a_saved_list_no_model_is_judged(self):
        listed(self, {})
        source = self.script.read_text()
        for changes in ({'model':'claude-opus-5-6'}, {'effort':'max'}, {'model':'claude-haiku-4-5'}):
            edited = source_files.configure(source, changes)
            self.assertLessEqual(changes.items(), source_files.model_info(edited).items())
        with self.assertRaisesRegex(ValueError, 'valid effort'):
            source_files.configure(source, {'effort':'enormous'})

    def test_catalog_shares_inspection_and_does_not_expose_cached_mutable_data(self):
        inspection._adapter.cache_clear()
        with patch.object(source_files, 'model_info', wraps=source_files.model_info) as parse:
            row = gallery.document(self.home, 'cleanup-haiku')
            before = parse.call_count
            self.assertGreater(before, 0)
            row['entries'][0]['model'].clear()
            current = gallery.document(self.home, 'cleanup-haiku')
            self.assertTrue(current['entries'][0]['model'])
            self.assertEqual(parse.call_count, before)

    def test_sorted_large_library_does_not_evict_every_adapter_on_each_visit(self):
        # A batch of independent scripts in one folder, only one enabled.
        from . import chain
        chain.manifest(self.folder).write_text('{"version":1,"stages":[{"type":"file","name":"10-cleanup.py"}]}')
        for i in range(300):
            path = self.folder / f'example-{i}.py'
            path.write_bytes(self.script.read_bytes())
            path.chmod(0o700)

        inspection._adapter.cache_clear()
        self.addCleanup(inspection._adapter.cache_clear)
        gallery.catalog(self.home)
        with patch.object(source_files, 'model_info', wraps=source_files.model_info) as parse:
            gallery.catalog(self.home)
            parse.assert_not_called()
            path.write_text(path.read_text().replace('claude-haiku-5-5', 'claude-opus-5-6'))
            doc = gallery.document(self.home, self.folder.name)
            parse.assert_called_once()
        edited = next(item for item in doc['entries'] if item['name'] == path.name)
        self.assertEqual(edited['model']['model'], 'claude-opus-5-6')

    def test_external_replacement_cannot_be_cached_under_the_old_identity(self):
        from . import chain
        old = chain._identity(self.script)
        self.script.write_text(self.script.read_text().replace('claude-haiku-5-5', 'claude-opus-5-6'))
        with self.assertRaisesRegex(ValueError, 'changed'):
            inspection.adapter(self.script, old)
        current, prompt = inspection.adapter(self.script, chain._identity(self.script))
        self.assertEqual(current['model'], 'claude-opus-5-6')
        self.assertEqual(prompt, 'system-prompt.md')

    def test_recording_never_parses_large_custom_programs(self):
        self.script.write_text(self.script.read_text() + 'x=1\n' * 64000)
        with patch.object(source_files.ast, 'parse', side_effect=AssertionError('avoid cold parsing')):
            self.assertEqual(self.home.resolve().step_info[0]['kind'], 'custom')
