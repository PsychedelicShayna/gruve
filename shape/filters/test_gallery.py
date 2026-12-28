"""Folder ownership, reversible file operations and executable consent through the same API."""
import os
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

from . import chain, gallery, source_files
from .presets import EXAMPLES
from ...service.pipeline import Home


CODE = '#!/usr/bin/python3 -PS\nimport sys\nprint(sys.stdin.read().upper())\n'
STEP = dict(type='file', name='10-cleanup.py')
LUNA = dict(type='luna', mode='preview', context=False, repairs=True)


def edit(name, source, original=None):
    return dict(name=name, source=source, original=original)


def link(name):
    return dict(type='preset', name=name)


class LibraryTests(TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home = Home(Path(temp.name))
        self.home.ensure()
        self.folder = self.home.presets / 'cleanup-luna'
        self.script = self.folder / STEP['name']
        self.prompt = self.folder / 'system-prompt.md'

    def doc(self, name='cleanup-luna'):
        return gallery.document(self.home, name)

    def save(self, doc, stages=None, changes=(), **kwargs):
        kwargs.setdefault('native', True)
        return gallery.save(self.home, doc['name'], doc['stamp'], stages, list(changes),
                            references=doc['references'], **kwargs)

    def test_missing_prompt_can_be_created_with_the_rest_of_the_document(self):
        self.prompt.unlink()
        doc = self.doc()
        self.assertIn('system-prompt.md', doc['problems'][0])
        self.assertEqual(doc['entries'][0]['prompt'], 'system-prompt.md')
        fixed = self.save(doc, changes=[edit('system-prompt.md', 'new instructions')])
        self.assertEqual(fixed['problems'], [''])

    def test_folder_owns_script_and_prompt_without_a_name_heuristic(self):
        rows = {r['name']:r for r in gallery.catalog(self.home)}
        self.assertNotIn('vim-jev', rows)
        self.assertNotIn('vim-luna', rows)
        for name, provider in [('cleanup-luna', 'openai'), ('cleanup-haiku', 'anthropic')]:
            doc = self.doc(name)
            self.assertEqual(doc['entries'][0]['name'], STEP['name'])
            self.assertEqual(doc['entries'][0]['model']['provider'], provider)
            self.assertEqual([e['kind'] for e in doc['entries']], ['python','prompt'])
            self.assertEqual(gallery.read(self.home, name, 'system-prompt.md')['kind'], 'prompt')
        for filename in ['../cleanup-haiku/10-cleanup.py', '.chain.json', 'keys/openai.b64', 'missing']:
            with self.subTest(filename=filename), self.assertRaises(ValueError):
                gallery.read(self.home, 'cleanup-luna', filename)

    def test_file_read_checks_caller_and_sibling_revisions_without_compiling_other_pipelines(self):
        sibling = self.home.presets / 'cleanup-haiku'
        parent = gallery.create(self.home, 'combined')
        self.save(parent, [link(self.folder.name), link(sibling.name)])
        self.home.select_preset('combined')

        def stamp():
            doc = self.doc()
            with patch.object(chain._Resolver, 'expand', side_effect=AssertionError('unnecessary compilation')), \
                    patch.object(gallery, '_entries', wraps=gallery._entries) as entries:
                opened = gallery.read(self.home, self.folder.name, self.script.name)
            entries.assert_called_once_with(self.folder)
            self.assertEqual(opened['stamp'], doc['stamp'])
            self.assertEqual(opened['source'], self.script.read_text())
            return opened['stamp']

        first = stamp()
        (sibling / 'system-prompt.md').write_text('different instructions')
        changed = stamp()
        self.assertNotEqual(changed, first)
        self.home.select_preset(None)
        self.assertNotEqual(stamp(), changed)
        parent = self.doc('combined')
        before = stamp()
        self.save(parent, [link(sibling.name)])
        self.assertNotEqual(stamp(), before)

    def test_edit_while_opening_a_file_cannot_be_overwritten_by_that_view(self):
        before = self.doc()
        original = gallery._file

        def changed_while_opening(*args):
            item, kind = original(*args)
            item.write_text('Edited outside the studio')
            return item, kind

        with patch.object(gallery, '_file', changed_while_opening):
            opened = gallery.read(self.home, self.folder.name, self.prompt.name)
        self.assertEqual(opened['source'], 'Edited outside the studio')
        self.assertEqual(opened['stamp'], before['stamp'])
        with self.assertRaises(gallery.Changed):
            self.save(before, changes=[edit(self.prompt.name, 'overwrite', opened['source'])])
        self.assertEqual(self.prompt.read_text(), 'Edited outside the studio')

    def test_opening_one_file_keeps_nested_link_and_manifest_checks(self):
        nested = self.folder / 'more'
        nested.mkdir()
        link = nested / 'linked-file'
        link.symlink_to(self.prompt)
        with self.assertRaisesRegex(ValueError, 'symlinks'):
            gallery.read(self.home, self.folder.name, self.script.name)
        link.unlink()
        chain.manifest(self.folder).write_text('{')
        with self.assertRaisesRegex(ValueError, 'manifest'):
            gallery.read(self.home, self.folder.name, self.script.name)

    def test_expanding_links_reuses_each_manifest_only_within_the_scan(self):
        # The first parent sorts before the child, the second one after it.
        for name in ('a-first', 'z-last'):
            self.save(gallery.create(self.home, name), [link(self.folder.name)])
        self.save(self.doc(), [STEP, {'type': 'trim'}])

        def models():
            with patch.object(chain, '_read', wraps=chain._read) as read:
                rows = {row['name']: row for row in gallery.catalog(self.home)}
            self.assertEqual([c.args[0] for c in read.call_args_list].count(self.folder), 1)
            for key in ('a-first', 'z-last'):
                self.assertEqual(rows[key]['step_info'], rows[self.folder.name]['step_info'])
            return rows[self.folder.name]['step_info']

        self.assertEqual(len(models()), 2)
        chain.manifest(self.folder).write_text('{"version":1, "stages":[{"type":"lower"}]}')
        self.assertEqual(models(), [{'kind': 'builtin', 'name': 'lower'}])

    def test_legacy_folder_gets_an_explicit_order_before_an_unused_script_is_added(self):
        doc = self.doc()
        self.assertTrue(doc['legacy'])
        doc = self.save(doc, changes=[edit('01-first.py', CODE)])
        self.assertFalse(doc['legacy'])
        self.assertEqual(doc['stages'], [STEP])
        self.assertTrue(os.access(self.folder/'01-first.py', os.X_OK))
        self.home.select_preset(doc['name'])
        self.assertEqual(self.home.resolve().stages, (self.script,))

    def test_invalid_change_leaves_all_other_edits_unsaved(self):
        contents = self.script.read_text(), self.prompt.read_text()
        changes = [edit('system-prompt.md', 'changed', contents[1]),
                   edit('10-cleanup.py', CODE + 'def invalid(:', contents[0])]
        with self.assertRaises(SyntaxError):
            self.save(self.doc(), [], changes)
        self.assertEqual((self.script.read_text(), self.prompt.read_text()), contents)
        self.assertFalse(chain.has_manifest(self.folder))

    def test_competing_edits_and_waiting_to_save(self):
        original = self.prompt.read_text()
        doc = self.doc()
        proposed = [edit('system-prompt.md', 'new', original)]
        with chain.scripts_in_use(self.home):
            with self.assertRaises(gallery.Busy):
                self.save(doc, changes=proposed)
            doc = self.save(doc, [STEP, dict(type='trim')])
        self.assertEqual(self.prompt.read_text(), original)
        self.prompt.write_text('elsewhere')
        with self.assertRaises(gallery.Changed):
            self.save(doc, changes=proposed)
        self.assertEqual(self.prompt.read_text(), 'elsewhere')
        self.assertEqual(len(self.doc()['stages']), 2)

    def test_a_single_save_installs_text_and_order_or_neither(self):
        old = self.prompt.read_text()
        doc = self.doc()
        proposed = [edit('system-prompt.md', 'new', old), edit('last.py', CODE)]
        stages = [dict(type='file', name='last.py'), STEP]
        real = gallery.Library.document

        def fail_after_publication(library, name):
            if (self.folder/'last.py').exists():
                raise OSError('simulated read failure')
            return real(library, name)

        with patch.object(gallery.Library, 'document', fail_after_publication), self.assertRaises(OSError):
            self.save(doc, stages, proposed)
        self.assertFalse((self.folder/'last.py').exists())
        self.assertEqual(self.prompt.read_text(), old)
        self.assertFalse(chain.has_manifest(self.folder))
        saved = self.save(self.doc(), stages, proposed)
        self.assertEqual(saved['stages'], stages)
        self.assertEqual(self.prompt.read_text(), 'new')
        self.assertFalse(os.access(self.prompt, os.X_OK))

    def test_deleting_a_file_that_would_still_run_is_rejected(self):
        remove = edit('10-cleanup.py', None, self.script.read_text())
        with self.assertRaisesRegex(ValueError, 'Missing or disabled'):
            self.save(self.doc(), changes=[remove])
        self.assertTrue(self.script.exists())
        doc = self.save(self.doc(), [], [remove])
        self.assertEqual(doc['stages'], [])
        self.assertFalse(self.script.exists())

    def test_linked_pipeline_has_its_own_save_and_all_callers_stay_valid(self):
        parent = gallery.create(self.home, 'parent')
        self.save(parent, [link('cleanup-luna'), dict(type='trim')])
        self.home.select_preset('parent')
        doc = self.doc()
        self.assertEqual(doc['used_by'], ['parent'])
        self.assertTrue(doc['active'])
        self.assertFalse(doc['selected'])
        with self.assertRaisesRegex(ValueError, 'Would break'):
            self.save(doc, [LUNA, STEP], allow_luna=True)
        with self.assertRaisesRegex(ValueError, 'used by'):
            gallery.trash(self.home, doc['name'], doc['stamp'])
        self.assertEqual(self.home.resolve().stages[0], self.script)

    def test_unrelated_changes_do_not_stale_a_folder_but_new_links_need_review(self):
        parent = gallery.create(self.home, 'parent')
        self.save(self.doc(), [STEP, dict(type='trim')])
        with self.assertRaises(gallery.Changed):
            self.save(parent, [link('cleanup-luna')])
        self.save(parent, [dict(type='upper')])
        self.save(self.doc('parent'), [link('cleanup-luna')])
        parent = self.doc('parent')
        self.prompt.write_text('changes a dependency')
        with self.assertRaises(gallery.Changed):
            self.save(parent, [])

    def test_active_consent_is_explicit_and_web_cannot_authorize_it(self):
        self.home.select_preset('cleanup-luna')
        doc = self.doc()
        for flags in ({}, {'native': False, 'allow_luna': True}):
            with self.assertRaises(gallery.NativeOnly):
                self.save(doc, [LUNA, STEP], **flags)
        self.assertIsNone(self.home.resolve().luna)
        self.save(doc, [LUNA, STEP], allow_luna=True)
        self.assertEqual(self.home.resolve().luna.mode, 'preview')
        doc = self.doc()
        with self.assertRaises(gallery.NativeOnly):
            self.save(doc, [], native=False)
        self.assertEqual(self.home.resolve().luna.mode, 'preview')

    def test_broken_reference_can_be_repaired_and_does_not_hide_other_items(self):
        name = 'missing'
        doc = gallery.create(self.home, name)
        self.save(self.doc(), [link(name)])
        (self.home.presets/name/'.chain.json').unlink()
        (self.home.presets/name).rmdir()
        broken = self.doc()
        self.assertTrue(broken['error'])
        self.assertIn(name, broken['problems'][0])
        self.assertFalse(self.doc('cleanup-haiku')['error'])
        self.assertFalse(self.save(broken, [STEP])['error'])

    def test_shared_copy_and_prompt_travel_together_and_trash_never_overwrites(self):
        source = CODE + "from pathlib import Path\nprompt = Path(__file__).with_suffix('.md')\n"
        doc = gallery.create_script(self.home, 'first.py', source)
        doc = self.save(doc, changes=[edit('first.md', 'first')])
        copied = gallery.duplicate(self.home, doc['name'], doc['stamp'], 'second.py')
        self.assertEqual(gallery.read(self.home, 'second.py', 'second.md')['source'], 'first')
        renamed = gallery.rename(self.home, copied['name'], copied['stamp'], 'third.py')
        self.assertFalse((self.home.presets/'second.md').exists())
        saved = gallery.trash(self.home, renamed['name'], renamed['stamp'])
        self.assertFalse((self.home.presets/'third.py').exists())
        self.assertFalse((self.home.presets/'third.md').exists())
        occupied = self.home.presets/'third.md'
        occupied.write_text('do not replace')
        with self.assertRaises(ValueError):
            gallery.restore(self.home, saved['id'])
        self.assertEqual(occupied.read_text(), 'do not replace')
        occupied.unlink()
        restored = gallery.restore(self.home, saved['id'])
        self.assertEqual(restored['name'], 'third.py')
        self.assertEqual(occupied.read_text(), 'first')

    def test_many_shared_prompts_use_one_listing_and_check_competing_names_again_on_the_next_open(self):
        root = self.home.presets
        code = CODE + "from pathlib import Path\nprompt = Path(__file__).with_suffix('.md')\n"
        for i in range(30):
            path = root / f'helper-{i}.py'
            path.write_text(code)
            path.chmod(0o700)
            path.with_suffix('.md').write_text(f'instructions {i}')
        chain.manifest(root / 'helper-5.py').write_text(
            '{"version":1,"stages":[{"type":"file","name":"self"}]}')
        listings = []
        children = Path.iterdir

        def count(folder):
            if folder == root:
                listings.append(folder)
            return children(folder)

        with patch.object(Path, 'iterdir', count):
            rows = {row['name']:row for row in gallery.catalog(self.home)}
            self.assertEqual(len(listings), 1)
        for i in (1, 5):
            owner, prompt = f'helper-{i}.py', f'helper-{i}.md'
            item = gallery.read(self.home, owner, prompt)
            self.assertEqual(item['source'], f'instructions {i}')
            self.assertEqual(item['stamp'], rows[owner]['revision'])
            self.assertEqual(len(rows[owner]['files']), 2)
            conflict = root / f'helper-{i}.other'
            conflict.write_text(CODE)
            conflict.chmod(0o700)
            self.assertEqual(len(self.doc(owner)['entries']), 1)
            with self.assertRaises(ValueError):
                gallery.read(self.home, owner, prompt)
            conflict.chmod(0o600)
            self.assertEqual(len(self.doc(owner)['entries']), 2)

    def test_retire_only_stock_command_folders_and_restore_them_unchanged(self):
        actions = EXAMPLES.parents[1]/'vim/examples'
        for name in ['vim-jev', 'vim-luna']:
            path = self.home.presets/name
            path.mkdir()
            action = path/'90-vim.action'
            data = (actions/name/action.name).read_bytes()
            action.write_bytes(data)
            action.chmod(0o700)
            doc = self.doc(name)
            saved = gallery.trash(self.home, name, doc['stamp'])
            self.assertFalse(path.exists())
            self.assertTrue(gallery.restore(self.home, saved['id'])['action'])
            self.assertEqual(action.read_bytes(), data)

    def test_unrelated_markdown_is_not_part_of_a_standalone_script(self):
        gallery.create_script(self.home, 'other.py', CODE)
        neighbor = self.home.presets/'other.md'
        neighbor.write_text('separate document')
        doc = self.doc('other.py')
        with self.assertRaises(ValueError):
            gallery.read(self.home, 'other.py', neighbor.name)
        gallery.trash(self.home, 'other.py', doc['stamp'])
        self.assertEqual(neighbor.read_text(), 'separate document')

    def test_hard_links_and_non_python_files_do_not_become_editable(self):
        other = self.home.root / 'outside'
        other.write_text(CODE)
        other.chmod(0o700)
        (self.folder/'unknown.py').hardlink_to(other)
        with self.assertRaises(ValueError):
            gallery.read(self.home, 'cleanup-luna', 'unknown.py')
        with self.assertRaises(ValueError):
            gallery.duplicate(self.home, 'cleanup-luna', self.doc()['stamp'], 'copy')

    def test_recognize_interpreters_without_running_anything(self):
        for line in ('#!/usr/bin/env python3', '#!/usr/bin/python3 -PS', '#!/usr/bin/env -S python3 -u'):
            self.assertTrue(source_files.python_header(line), line)
        for line in ('#!/usr/bin/env bash', '#!/bin/sh # python', '#!/usr/bin/python3 -c',
                     '#!/usr/bin/env no-python', '#!/bin/echo python3', '#!python3'):
            self.assertFalse(source_files.python_header(line), line)
        self.assertIsNone(source_files.model_info('raise RuntimeError("do not execute")'))

    def test_nested_selection_and_broken_callers_stay_protected(self):
        self.home.active_preset.unlink(missing_ok=True)
        self.home.active_preset.symlink_to(self.script)
        doc = self.doc()
        self.assertTrue(doc['active'])
        self.assertFalse(doc['selected'])
        self.assertTrue(chain.load(self.home, doc['name'])['active'])
        with self.assertRaises(gallery.NativeOnly):
            self.save(doc, [], native=False)
        with self.assertRaisesRegex(ValueError, 'selected directly'):
            self.save(doc, [], [edit(self.script.name, None, self.script.read_text())])
        self.home.select_preset('none')
        parent = self.save(gallery.create(self.home, 'parent'), [link('cleanup-luna'), dict(type='trim')])
        self.home.select_preset('parent')
        (self.home.presets/'parent'/'.chain.json').write_text(
            '{"version":1,"stages":[{"type":"preset","name":"cleanup-luna"},{"type":"preset","name":"lost"}]}')
        self.assertTrue(self.doc()['active'])
        self.assertEqual(parent['stages'][0], link('cleanup-luna'))

    def test_impact_stamps_include_callers_and_selection_identity_but_ignore_runtime_files(self):
        for name in ('first', 'other'):
            self.save(gallery.create(self.home, name), [link('cleanup-luna')])
        self.home.select_preset('first')
        draft = self.doc()
        self.home.select_preset('other')
        with self.assertRaises(gallery.Changed):
            self.save(draft, [])
        draft = self.doc()
        self.save(self.doc('first'), [dict(type='trim'), link('cleanup-luna')])
        with self.assertRaises(gallery.Changed):
            self.save(draft, [])
        draft = self.doc()
        self.save(gallery.create(self.home, 'parent'), [link('first')])
        with self.assertRaises(gallery.Changed):
            self.save(draft, [])
        draft = self.doc()
        self.assertEqual(draft['callers'], ['first', 'other', 'parent'])
        (self.folder/'__pycache__').mkdir()
        (self.folder/'run.log').write_text('runtime only')
        self.save(draft, [STEP, dict(type='upper')])
        self.assertEqual((self.folder/'run.log').read_text(), 'runtime only')

    def test_draft_cannot_take_a_prompt_by_choosing_an_existing_stem(self):
        paired = CODE + "from pathlib import Path\nprompt = Path(__file__).with_suffix('.md')\n"
        doc = gallery.create_script(self.home, 'one.py', paired)
        neighbor = self.home.presets/'two.md'
        neighbor.write_text('independent')
        for operation in (gallery.rename, gallery.duplicate):
            with self.assertRaisesRegex(ValueError, 'prompt'):
                operation(self.home, 'one.py', doc['stamp'], 'two.py')
        with self.assertRaisesRegex(ValueError, 'prompt'):
            gallery.create_script(self.home, 'two.py', paired)
        other = gallery.create_script(self.home, 'two.py', CODE)
        with self.assertRaisesRegex(ValueError, 'prompt'):
            self.save(other, changes=[edit('two.py', paired, CODE)])
        doc = self.save(doc, changes=[edit('one.md', 'instructions')])
        with self.assertRaisesRegex(ValueError, 'prompt'):
            gallery.duplicate(self.home, 'two.py', self.doc('two.py')['stamp'], 'one')
        self.assertEqual(neighbor.read_text(), 'independent')
        self.assertEqual(self.doc('one.py')['stamp'], doc['stamp'])

    def test_bad_links_are_explained_and_reads_share_the_recording_lock(self):
        with chain.lock(self.home, shared=True):
            self.assertTrue(self.home.resolve())
            self.assertTrue(gallery.catalog(self.home))
        (self.folder/'link').symlink_to('system-prompt.md')
        row = next(r for r in gallery.catalog(self.home) if r['name'] == self.folder.name)
        self.assertTrue(row['folder'])
        self.assertIn('symlinks', row['error'])
        with self.assertRaisesRegex(ValueError, 'symlinks'):
            gallery.trash(self.home, row['name'], row['revision'])

    def test_cannot_remove_the_instructions_of_a_known_cleanup(self):
        old = self.prompt.read_text()
        with self.assertRaisesRegex(ValueError, 'still needs'):
            self.save(self.doc(), changes=[edit(self.prompt.name, None, old)])
        self.assertEqual(self.prompt.read_text(), old)
        self.assertFalse(gallery.trashed(self.home))
        with self.assertRaisesRegex(ValueError, 'needs system-prompt'):
            self.save(gallery.create(self.home, 'new'), [STEP], [edit(STEP['name'], self.script.read_text())])

    def test_local_removal_can_be_restored_after_reopening_without_rescheduling_or_overwrite(self):
        data = self.script.read_text()
        removed = self.save(self.doc(), [], [edit(self.script.name, None, data)])
        self.assertEqual(removed['stages'], [])
        reopened = Home(self.home.root)
        item, = gallery.trashed(reopened)
        self.assertEqual((item['name'], item['filename']), (self.folder.name, self.script.name))
        self.script.write_text('different')
        with self.assertRaises(gallery.Changed):
            gallery.restore(reopened, item['id'])
        self.assertEqual(self.script.read_text(), 'different')
        self.script.unlink()
        with chain.scripts_in_use(self.home), self.assertRaises(gallery.Busy):
            gallery.restore(reopened, item['id'])
        result = gallery.restore(reopened, item['id'])
        self.assertEqual(result['stages'], [])
        self.assertEqual(self.script.read_text(), data)
        self.assertTrue(os.access(self.script, os.X_OK))
        self.assertEqual(gallery.trashed(reopened), [])

    def test_malformed_pipeline_restores_exactly_and_still_reports_the_error(self):
        broken = self.folder/'.chain.json'
        broken.write_bytes(b'{"bad":\n')
        old = {f.name: f.read_bytes() for f in self.folder.iterdir()}
        row = next(r for r in gallery.catalog(self.home) if r['name'] == self.folder.name)
        ticket = gallery.trash(self.home, row['name'], row['revision'])
        self.assertFalse(self.folder.exists())
        self.assertEqual(gallery.trashed(self.home)[0]['id'], ticket['id'])
        with patch.object(Path, 'rmdir', side_effect=PermissionError):
            result = gallery.restore(self.home, ticket['id'])
        self.assertIn('manifest', result['error'])
        self.assertEqual({f.name:f.read_bytes() for f in self.folder.iterdir()}, old)
        self.assertFalse(gallery.trashed(self.home))

    def test_failed_luna_save_keeps_original_approval(self):
        doc = self.save(self.doc(), [LUNA, STEP])
        self.home.select_preset(doc['name'])
        old = self.doc()
        real = gallery.Library.document

        def fail(view, name):
            if view.rows[name]['editing'] == 'apply':
                raise OSError('post-publication read failed')
            return real(view, name)

        with patch.object(gallery.Library, 'document', fail), self.assertRaises(OSError):
            self.save(old, [dict(LUNA, mode='apply'), STEP], allow_luna=True)
        self.assertEqual(self.home.resolve().luna.mode, 'preview')

    def test_runtime_file_changed_during_copy_survives(self):
        log = self.folder/'output.log'
        log.write_text("before")
        real = gallery._stage

        def change(*args):
            pairs = real(*args)
            log.write_text("after")
            return pairs

        with patch.object(gallery, '_stage', change), self.assertRaises(gallery.Changed):
            self.save(self.doc(), changes=[edit('unused.py', CODE)])
        self.assertEqual(log.read_text(), 'after')
        self.assertFalse((self.folder/'unused.py').exists())

    def test_only_publication_reserves_scripts_and_a_single_prompt_skips_copy(self):
        real = gallery.Library

        def scan(home):
            with chain.scripts_in_use(home):
                return real(home)

        # Every scan is outside the exclusive reservation, including the reply.
        with patch.object(gallery, 'Library', scan):
            doc = self.save(self.doc(), changes=[edit('unused.py', CODE)])
            with patch.object(gallery, '_copy_folder', side_effect=AssertionError):
                doc = self.save(doc, changes=[edit(self.prompt.name, 'new', self.prompt.read_text())])
            renamed = gallery.rename(self.home, doc['name'], doc['stamp'], 'renamed')
            item = gallery.trash(self.home, renamed['name'], renamed['stamp'])
            gallery.restore(self.home, item['id'])

    def test_new_script_cannot_overwrite_a_document_created_during_staging(self):
        doc = self.save(self.doc(), [STEP, dict(type='trim')])
        other = self.folder/'other.py'
        real = gallery._stage

        def concurrent_creation(*args):
            pairs = real(*args)
            other.write_text('external work')
            return pairs

        with patch.object(gallery, '_stage', concurrent_creation), self.assertRaises(FileExistsError):
            self.save(doc, changes=[edit(other.name, CODE)])
        self.assertEqual(other.read_text(), 'external work')

    def test_trash_supports_long_pipeline_names_and_nested_broken_links(self):
        name = "x" * 225
        folder = self.home.presets / name
        folder.mkdir()
        directory = folder / 'resources'
        directory.mkdir()
        (directory / 'link').symlink_to('missing')
        row = next(r for r in gallery.catalog(self.home) if r['name'] == name)
        receipt = gallery.trash(self.home, name, row['revision'])
        self.assertEqual(gallery.trashed(Home(self.home.root))[0]['name'], name)
        restored = gallery.restore(self.home, receipt['id'])
        self.assertIn('symlinks', restored['error'])
        self.assertEqual(os.readlink(directory / 'link'), 'missing')
        self.assertFalse(gallery.trashed(self.home))

    def test_two_unreadable_orders_can_be_trashed_independently(self):
        for name in ('broken', 'damaged'):
            path = self.home.presets/name
            path.mkdir()
            (path/'.chain.json').write_text('{')
        for name in ('broken','damaged'):
            item = next(r for r in gallery.catalog(self.home) if r['name'] == name)
            self.assertTrue(gallery.trash(self.home, name, item['revision']))
        self.assertEqual(len(gallery.trashed(self.home)), 2)

    def test_a_recording_can_read_its_plan_during_duplicate(self):
        self.home.select_preset(self.folder.name)
        copy = gallery._copy_folder

        def concurrent(source, target):
            with chain.lock(self.home, shared=True, timeout=0):
                self.assertEqual(self.home.resolve().stages, (self.script,))
            return copy(source, target)

        with patch.object(gallery, '_copy_folder', concurrent):
            result = gallery.duplicate(self.home, self.folder.name, self.doc()['stamp'], 'another')
        self.assertEqual(result['stages'], [STEP])
