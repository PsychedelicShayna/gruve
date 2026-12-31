"""A reviewed chain and the delivery pipeline must agree about what runs."""
import asyncio
import json
import tempfile
import subprocess
import sys
import unittest
from concurrent.futures import ThreadPoolExecutor
from threading import Barrier
from unittest.mock import patch

from . import chain, gallery, stages
from ...post import studio
from ...service import pipeline
from ..luna.session import Result


def script(path, body='cat'):
    path.write_text('#!/bin/sh\n' + body + '\n')
    path.chmod(0o700)
    return path


def file(name):
    return {'type': 'file', 'name': name}


def preset(name):
    return {'type': 'preset', 'name': name}


class ChainTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = pipeline.Home(tmp.name)
        self.folder = self.home.presets / 'mine'
        self.folder.mkdir(parents=True)
        self.home.ensure()
        self.output = self.home.inputs / 'output'
        script(self.home.inputs / 'sink', 'cat > output')
        self.home.select_input('sink')
        self.home.select_preset('mine')

    def save(self, stages, name='mine'):
        return chain.save(self.home, name, chain.load(self.home, name)['revision'], stages)

    def deliver(self, text, **options):
        async def publish(**_):
            pass
        return asyncio.run(pipeline.deliver(self.home.resolve(), text, publish, **options))

    def test_only_direct_opt_in_and_text_delivery_for_luna(self):
        step = dict(type='luna', mode='preview', context=False, repairs=False)
        script(self.folder / 'send.action')
        script(self.home.presets / 'other.action')
        for stages in ([dict(step, mode='enabled')], [dict(step, context=1)], [dict(step, repairs='off')],
                       [dict(step, model='x')], [step, step], [{'type':'trim'}, step],
                       [step, file('send.action')], [step, preset('other.action')]):
            with self.subTest(stages), self.assertRaises(ValueError):
                self.save(stages)
        parent = self.home.presets / 'parent'
        parent.mkdir()
        self.save([step])
        self.assertNotIn('mine', [p['name'] for p in chain.load(self.home,'parent')['presets']])
        with self.assertRaisesRegex(ValueError, 'directly'):
            self.save([preset('mine')], 'parent')
        self.save([])
        self.save([preset('mine')], 'parent')
        with self.assertRaisesRegex(ValueError, 'Would break'):
            self.save([step])

    def test_only_luna_can_stand_before_a_graph(self):
        studio.make_processor(self.home, 'graph')
        folder = self.home.presets / 'graph'
        entry = file(stages.post_entry(folder).name)
        step = dict(type='luna', mode='apply', context=False, repairs=False)
        self.save([step, entry], 'graph')
        luna, program = stages.preset_stages(folder)
        self.assertEqual((luna, program.file.parent), (stages.Luna('apply', False, False), folder))
        self.assertEqual(chain.load(self.home, 'graph')['stages'], [step, entry])
        for steps in ([], [step], [entry, step], [step, step, entry], [step, entry, entry], [entry, entry],
                      [step, {'type': 'trim'}, entry], [step, entry, {'type': 'trim'}], [step, file('edit.py')],
                      [step, preset('graph')], [{'type': 'trim'}, entry]):
            with self.subTest(steps):
                with self.assertRaises(ValueError):
                    self.save(steps, 'graph')
                # The recorder and the library refuse the same list when it was written by hand.
                manifest = chain.manifest(folder)
                saved = manifest.read_text()
                manifest.write_text(json.dumps(dict(version=1, stages=steps)))
                with self.assertRaises(ValueError):
                    stages.preset_stages(folder)
                row = next(row for row in gallery.catalog(self.home) if row['name'] == 'graph')
                self.assertTrue(row['error'])
                manifest.write_text(saved)
        # Other profiles still cannot call a graph as one of their steps.
        with self.assertRaisesRegex(ValueError, 'node'):
            self.save([preset('graph')])
        chain.manifest(folder).write_text(json.dumps(dict(version=1, stages=[entry])))
        with self.assertRaisesRegex(ValueError, 'Only Luna'):
            stages.preset_stages(folder)
        chain.manifest(folder).unlink()
        self.save([step, entry], 'graph')
        self.save([entry], 'graph')
        self.assertFalse(chain.has_manifest(folder))

    def test_saving_luna_before_an_active_graph_needs_approval_and_can_be_undone(self):
        studio.make_processor(self.home, 'graph')
        self.home.select_preset('graph')
        entry = file(stages.post_entry(self.home.presets / 'graph').name)
        step = dict(type='luna', mode='apply', context=False, repairs=False)
        row = gallery.document(self.home, 'graph')
        with self.assertRaises(gallery.NativeOnly):
            gallery.save(self.home, 'graph', row['stamp'], [step, entry], [], native=True)
        self.assertIsNone(self.home.resolve().luna)
        saved = gallery.save(self.home, 'graph', row['stamp'], [step, entry], [], native=True, allow_luna=True)
        self.assertEqual(self.home.resolve().luna.mode, 'apply')
        with self.assertRaises(gallery.Changed):
            gallery.save(self.home, 'graph', row['stamp'], [entry], [], native=True)
        # A failed save puts the list back.
        with patch.object(gallery.Library, 'document', side_effect=[saved, OSError('full')]):
            with self.assertRaisesRegex(OSError, 'full'):
                gallery.save(self.home, 'graph', saved['stamp'], [entry], [], native=True)
        self.assertEqual(self.home.resolve().luna.mode, 'apply')
        row = gallery.document(self.home, 'graph')
        gallery.save(self.home, 'graph', row['stamp'], [entry], [], native=True)
        self.assertFalse(chain.has_manifest(self.home.presets / 'graph'))
        self.assertIsNone(self.home.resolve().luna)

    def test_a_legacy_wheel_selection_cannot_reuse_an_earlier_luna_approval(self):
        step = dict(type="luna", mode="preview", context=False, repairs=False)
        self.save([step])
        self.assertEqual(self.home.resolve().luna.mode, "preview")
        # Replace the symlink as an old i3blocks process would, even to the same name.
        link = self.home.root / "from-wheel"
        link.symlink_to("presets/mine")
        link.replace(self.home.active_preset)
        self.save([step, {"type":"trim"}])
        with self.assertRaisesRegex(ValueError, 'approve Luna'):
            self.home.resolve()
        self.home.activate_preset("mine", lambda step: True)
        self.assertEqual(self.home.resolve().luna.mode, "preview")
        # An external edit must not silently turn a preview into applied edits.
        path = chain.manifest(self.folder)
        path.write_text(path.read_text().replace('"preview"', '"apply"'))
        with self.assertRaisesRegex(ValueError, 'approve Luna'):
            self.home.resolve()
        self.home.select_preset("none")
        self.assertIsNone(self.home.resolve().luna)

    def test_preview_stays_raw_and_apply_runs_before_regular_filters(self):
        step = dict(type='luna', mode='preview', context=False, repairs=True)
        more = {'type':'suffix','text':'!'}
        self.save([step, more])
        raw, result = 'Red. Luna fix red.', Result('Blue.')
        self.assertIsNone(self.deliver(raw, edited=result))
        self.assertEqual(self.output.read_text(), raw + '!')
        self.save([dict(step, mode='apply'), more])
        self.assertIsNone(self.deliver(raw, edited=result))
        self.assertEqual(self.output.read_text(), 'Blue.!')
        self.assertIn('Luna unavailable', self.deliver(raw))
        self.assertEqual(self.output.read_text(), raw + '!')
        self.save([dict(step, mode='apply'), {'type':'replace','find':'Blue.','replace':''}])
        self.assertIn('delivered raw', self.deliver(raw, edited=result))
        self.assertEqual(self.output.read_text(), raw)

    def test_legacy_import_reorder_reuse_and_omit_without_modifying_files(self):
        script(self.folder / '20-second', 'cat; printf 2')
        script(self.folder / '10-first', 'cat; printf 1')
        unused = script(self.folder / '30-unused', 'exit 1')
        (self.folder / 'notes').write_text('private')
        script(self.folder / '.hidden', 'exit 2')
        doc = chain.load(self.home, 'mine')
        self.assertEqual(doc['stages'], [file('10-first'), file('20-second'), file('30-unused')])
        self.assertEqual(doc['input'], 'sink')
        self.assertTrue(doc['active'])
        self.assertEqual(doc['files'], [{'name': s['name'], 'action': False} for s in doc['stages']])
        self.assertFalse(chain.manifest(self.folder).exists())
        stages = [file('20-second'), file('10-first'), file('20-second')]
        self.assertEqual(self.save(stages)['stages'], stages)
        self.assertEqual(json.loads((self.folder / '.chain.json').read_text()), {'version': 1, 'stages': stages})
        self.assertEqual(unused.read_text(), '#!/bin/sh\nexit 1\n')
        self.assertIsNone(self.deliver('X'))
        self.assertEqual(self.output.read_text(), 'X212')
        self.save([])
        self.assertIsNone(self.deliver('unchanged'))
        self.assertEqual(self.output.read_text(), 'unchanged')

    def test_empty_folder_and_literal_transforms(self):
        self.assertEqual(chain.load(self.home, 'mine')['stages'], [])
        self.save([{'type': 'trim'}, {'type': 'lower'}, {'type': 'spaces'},
                   {'type': 'replace', 'find': 'a.', 'replace': '$1'}, {'type': 'upper'},
                   {'type': 'prefix', 'text': '<'}, {'type': 'suffix', 'text': '>\n'}])
        self.assertIsNone(self.deliver('   A.  aB\n\tcafé a. '))
        self.assertEqual(self.output.read_text(), '<$1 AB CAFÉ $1>\n')
        self.save([{'type': 'replace', 'find': 'erase', 'replace': ''}])
        self.assertIn('delivered raw', self.deliver('erase'))
        self.assertEqual(self.output.read_text(), 'erase')

    def test_single_executable_sidecar_preserves_link_cwd_and_filename_on_rename(self):
        path = script(self.home.presets / 'single', 'cat; cat .sibling')
        (path.parent / '.sibling').write_text('ok')
        self.home.select_preset('single')
        link = self.home.active_preset.readlink()
        inode = path.stat().st_ino
        stages = [file('single'), {'type': 'upper'}]
        self.assertEqual(self.save(stages, 'single')['stages'], stages)
        self.assertEqual(path.stat().st_ino, inode)
        self.assertEqual(self.home.active_preset.readlink(), link)
        self.assertIsNone(self.deliver('x'))
        self.assertEqual(self.output.read_text(), 'XOK')
        sidecar = path.parent / '.single.chain.json'
        moved = path.rename(path.parent / 'new')
        sidecar.rename(chain.manifest(moved))
        self.assertEqual(chain.load(self.home, 'new')['stages'][0], file('new'))
        with self.assertRaises(ValueError):
            self.save([file('mine')], 'new')

    def test_nested_action_consumes_text_and_upstream_failure_never_pastes(self):
        action = script(self.home.presets / 'edit.action', 'cat > .command')
        command = action.parent / '.command'
        nested = self.home.presets / 'nested'
        nested.mkdir()
        script(nested / 'first', 'cat; cat .local')
        (nested / '.local').write_text('!')
        self.save([file('first'), preset('edit.action')], 'nested')
        doc = self.save([{'type': 'upper'}, preset('nested')])
        self.assertIn({'name': 'nested', 'action': True}, doc['presets'])
        self.assertIsNone(self.deliver('hello'))
        self.assertEqual(command.read_text(), 'HELLO!')
        command.unlink()
        for stage in ([preset('nested'), {'type': 'trim'}], [preset('nested'), preset('edit.action')]):
            with self.assertRaises(ValueError):
                self.save(stage)
        script(self.folder / 'bad', 'exit 1')
        for first in (file('bad'), {'type': 'replace', 'find': 'erase', 'replace': ''}):
            self.save([first, preset('nested')])
            with self.assertRaises(RuntimeError):
                self.deliver('erase')
            self.assertFalse(command.exists())
            self.assertFalse(self.output.exists())
        action.chmod(0o600)
        with self.assertRaises(ValueError):
            self.home.resolve()

    def test_recursive_cycles_and_reverse_references(self):
        for name in ('a', 'b'):
            (self.home.presets / name).mkdir()
        self.save([preset('a')])
        self.save([preset('b')], 'a')
        with self.assertRaisesRegex(ValueError, 'Circular'):
            self.save([preset('mine')], 'b')
        with self.assertRaisesRegex(ValueError, 'Circular'):
            self.save([preset('mine')])
        with self.assertRaisesRegex(ValueError, 'used by'):
            chain.check_unreferenced(self.home, 'a')
        self.save([])
        chain.check_unreferenced(self.home, 'a')

    def test_invalid_stages_and_paths_are_not_published(self):
        script(self.folder / '.hidden')
        (self.folder / 'notes').write_text('text')
        for bad in (None, {}, [None], [{'type': []}], [{'type': 'shell'}], [{'type': 'trim', 'extra': 1}],
                    [{'type': 'replace', 'find': '', 'replace': 'x'}], [{'type': 'suffix', 'text': 3}],
                    [{'type': 'prefix', 'text': '\0'}], [{'type': 'upper'}] * 129,
                    [file('notes')], [file('.hidden')], [file('../other')], [preset('../mine')],
                    [preset('/tmp')], [preset('none')], [preset('unknown')]):
            with self.subTest(stages=bad), self.assertRaises(ValueError):
                self.save(bad)
        self.assertFalse(chain.manifest(self.folder).exists())
        for name in (None, '../mine', '.', '/tmp', 5):
            with self.assertRaises(ValueError):
                chain.load(self.home, name)

    def test_symlink_and_malformed_manifest_never_fall_back_to_legacy(self):
        target = script(self.home.presets / 'single')
        alias = self.home.presets / 'alias'
        alias.symlink_to(target)
        nested = self.home.presets / 'sub'
        cache = nested / '__pycache__'
        cache.mkdir(parents=True)
        (cache / 'data').write_text('ignored')
        self.save([preset('sub')])
        with self.assertRaises(ValueError):
            self.save([preset('alias')])
        (cache / '.link').symlink_to(target)
        with self.assertRaises(ValueError):
            self.home.resolve()
        sidecar = chain.manifest(self.folder)
        sidecar.write_text('bad json')
        with self.assertRaises(ValueError):
            self.home.resolve()
        sidecar.unlink()
        sidecar.symlink_to(target)
        with self.assertRaises(ValueError):
            self.home.resolve()
        self.assertFalse(self.output.exists())

    def test_revision_tracks_dependencies_and_rejects_competing_writes(self):
        child = script(self.home.presets / 'child')
        stale = self.save([preset('child')])['revision']
        script(child, 'cat; printf x')
        with self.assertRaisesRegex(ValueError, 'reload'):
            chain.save(self.home, 'mine', stale, [])
        revision = chain.load(self.home, 'mine')['revision']
        barrier = Barrier(2)

        def compete(kind):
            barrier.wait(timeout=5)
            try:
                chain.save(self.home, 'mine', revision, [{'type': kind}])
            except ValueError as exc:
                self.assertIn('reload', str(exc))
                return False
            return True

        with ThreadPoolExecutor(max_workers=2) as pool:
            self.assertCountEqual(pool.map(compete, ['upper', 'lower']), [True, False])

    def test_library_stage_becoming_an_action_requires_new_review(self):
        child = self.home.presets / 'child'
        child.mkdir()
        script(child / '10-filter')
        draft = chain.load(self.home, 'mine')
        script(child / '90-edit.action')
        with self.assertRaisesRegex(ValueError, 'reload'):
            chain.save(self.home, 'mine', draft['revision'], [preset('child')])
        self.assertFalse(chain.manifest(self.folder).exists())

    def test_failed_atomic_publish_keeps_previous_manifest_and_cleans_temp(self):
        self.save([{'type': 'trim'}])
        with patch.object(chain.os, 'replace', side_effect=OSError('full')), self.assertRaises(OSError):
            self.save([])
        self.assertEqual(chain.load(self.home, 'mine')['stages'], [{'type': 'trim'}])
        self.assertEqual(list(self.folder.iterdir()), [chain.manifest(self.folder)])

    def test_child_edit_cannot_break_an_existing_callers_delivery_mode(self):
        (self.home.presets / 'child').mkdir()
        script(self.home.presets / 'run.action')
        self.save([preset('child'), {'type': 'upper'}])
        with self.assertRaisesRegex(ValueError, 'mine'):
            self.save([preset('run.action')], 'child')
        self.assertEqual(chain.load(self.home, 'child')['stages'], [])

    def test_lock_excludes_an_independent_editor_process(self):
        probe = '''
import fcntl, os, sys
fd = os.open(sys.argv[1], os.O_RDONLY | os.O_DIRECTORY)
try:
    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError:
    sys.exit(0)
sys.exit(1)
'''
        with chain.lock(self.home):
            subprocess.run([sys.executable, '-c', probe, self.home.presets], check=True, timeout=5)

    def test_disabled_single_file_keeps_its_references(self):
        single = script(self.home.presets / 'single')
        self.save([preset('mine')], 'single')
        single.chmod(0o600)
        with self.assertRaisesRegex(ValueError, 'used by'):
            chain.check_unreferenced(self.home, 'mine')

    def test_unsearchable_manifest_never_falls_back_to_raw_paste(self):
        script(self.home.presets / 'edit.action')
        self.save([preset('edit.action')])
        sidecar = chain.manifest(self.folder)
        original = type(sidecar).lstat

        def denied(path):
            if path == sidecar:
                raise PermissionError('cannot inspect chain')
            return original(path)

        with patch.object(type(sidecar), 'lstat', denied), self.assertRaises(PermissionError):
            self.deliver('never paste')
        self.assertFalse(self.output.exists())
