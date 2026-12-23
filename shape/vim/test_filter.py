"""Synthetic model decisions and editor peers only; never access the desktop."""
import json
import os
import socket
import struct
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

from . import filter as vim, target


class VimPlanTest(unittest.TestCase):
    def test_spoken_examples(self):
        for text, label, count, keys in (
            ('dg top', 'delete_to_top', 1, 'dgg'),
            ('D shift G', 'delete_to_bottom', 1, 'dG'),
            ('delete three words', 'delete_words', 3, '3dw'),
            ('delete five, no actually three words', 'delete_words', 3, '3dw'),
            ('go to line 512', 'goto_line', 512, '512G'),
            ('go to line five hundred and twelve', 'goto_line', 512, '512G'),
            ('rot thirteen three lines above the current line', 'rot13_above', 3, '3g??'),
            ('rot13 the next twenty-one lines', 'rot13_lines', 21, '21g??'),
            ('go back', 'undo', 1, '1u'), ('retry', 'redo', 1, '1\x12'),
        ):
            with self.subTest(text=text), patch.object(vim.decisions, 'decide', return_value=label) as decide:
                action = vim.plan('openai', text)
                self.assertEqual(action, vim.Action(label, count))
                self.assertEqual(vim._payload(action, {}, text), (label, keys))
                provider, _, original, choices = decide.call_args.args
                self.assertEqual((provider, original), ('openai', text))
                self.assertIn(label, choices)

    def test_cancel_overrides_destructive_prediction(self):
        with patch.object(vim.decisions, 'decide', return_value='delete_to_bottom') as decide:
            for text in ('Delete the file. Wait no never mind!', 'delete five, no, cancel', 'Cancel that.'):
                self.assertEqual(vim.plan('openrouter', text), vim.Action('cancel'))
            decide.assert_not_called()

    def test_unknown_action_or_ambiguous_count_fails_closed(self):
        for label, text in ((':!id', 'run command'), ('delete_words', 'delete 0 words'),
                            ('delete_lines', 'delete 1000 lines'), ('delete_lines', 'delete two or three lines'),
                            ('delete_lines', 'delete five words, I mean lines'), ('goto_line', 'go to line'), ('goto_line', 'go to line -3')):
            with self.subTest(text=text), patch.object(vim.decisions, 'decide', return_value=label):
                with self.assertRaises(ValueError):
                    vim.plan('openai', text)

    def test_mapping_keys_stay_local_and_must_be_reviewable(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / 'mappings.json'
            self.assertEqual(vim._mappings(path), {})
            path.write_text(json.dumps({'trim the top': 'delete_to_top', 'format this': {'keys': '<leader>cf'}}))
            mappings = vim._mappings(path)
            with patch.object(vim.decisions, 'decide', return_value='mapping_1') as decide:
                action = vim.plan('openrouter', 'format this', mappings)
                self.assertEqual(vim._payload(action, mappings, ''), ('mapping', '<leader>cf'))
                self.assertNotIn('<leader>cf', repr(decide.call_args))
                self.assertIn('delete_to_top', decide.call_args.args[1])
            for raw in ('dd', ':!id', '<leader>cf<CR>', '<Plug>(fmt)|quit'):
                path.write_text(json.dumps({'format this': {'keys': raw}}))
                with self.assertRaises(ValueError):
                    vim._mappings(path)


class VimExecutionTest(unittest.TestCase):
    def setUp(self):
        self.focus = self.enterContext(patch.object(target, 'focused', return_value=(90, 123)))
        self.enterContext(patch.object(target, 'connect'))
        self.state = [101, 2, 8, [10, 0]]
        self.rpc = self.enterContext(patch.object(target, 'rpc', side_effect=[self.state, True]))
        self.decide = self.enterContext(patch.object(vim.decisions, 'decide', return_value='cancel'))
        self.code = self.enterContext(patch.object(vim.inference, 'code'))

    def test_cancel_never_edits_or_generates(self):
        vim.execute('openai', 'unrelated dictation', {})
        self.assertEqual(self.rpc.call_count, 1)
        self.code.assert_not_called()

    def test_code_is_data_not_part_of_lua_or_keys(self):
        self.decide.return_value = 'generate_code'
        self.code.return_value = "print('hello')\n:!id\n<CR>"
        vim.execute('openrouter', 'generate code to say hello', {})
        self.code.assert_called_once_with(vim._CODE, 'generate code to say hello')
        _, script, tui, _, state, kind, value, count = self.rpc.call_args.args
        self.assertEqual((tui, state, kind, value, count),
                         (123, self.state, 'code', ["print('hello')", ':!id', '<CR>'], 1))
        self.assertNotIn(':!id', script)

    def test_focus_change_after_inference_never_edits(self):
        self.focus.side_effect = [(90, 123), (90, 234)]
        self.decide.return_value = 'delete_to_top'
        with self.assertRaisesRegex(RuntimeError, 'focus changed'):
            vim.execute('openai', 'dg top', {})
        self.assertEqual(self.rpc.call_count, 1)
        self.code.assert_not_called()

    def test_editor_refusal_is_not_retried(self):
        self.rpc.side_effect = [self.state, RuntimeError('refused')]
        self.decide.return_value = 'delete_to_bottom'
        with self.assertRaisesRegex(RuntimeError, 'refused'):
            vim.execute('openai', 'D shift G', {})
        self.assertEqual(self.rpc.call_count, 2)


class VimTargetTest(unittest.TestCase):
    def test_tmux_rejects_noninteractive_or_client_specific_panes(self):
        with patch.object(target, '_output') as output, patch.object(target, '_in_window', return_value=True), \
                patch.object(target, '_process', return_value=(12, 20, True)):
            for flags in ('0 0|active-pane,focused', '1 0|', '0 1|'):
                output.return_value = f'12 /dev/pts/5 0 root 0 {flags}'
                with self.assertRaises(RuntimeError):
                    target._pane(91, 20)

    def test_only_foreground_editor_in_active_pane(self):
        with patch.object(target, '_output', side_effect=['90', '12'] * 2), \
                patch.object(target, '_pane', return_value=20), patch.object(target, '_editors') as editors:
            editors.return_value = [(123, (1, 20, True)), (456, (1, 21, True)), (789, (1, 20, False))]
            self.assertEqual(target.focused(), (90, 123))
            editors.return_value.append((345, (1, 20, True)))
            with self.assertRaises(RuntimeError):
                target.focused()

    def test_window_id_and_original_pty_are_both_required(self):
        with patch.object(Path, 'read_bytes', return_value=b'WINDOWID=90\0'), \
                patch.object(target, '_process', side_effect=lambda pid: {1: (0, 0, False),
                    20: (30, 101, True), 30: (40, 102, True)}[pid]):
            self.assertFalse(target._in_window(20, 40, 91))
            self.assertFalse(target._in_window(20, 40, 90))
            self.assertTrue(target._in_window(30, 40, 90))

    def test_socket_peer_must_be_expected_server_and_owner(self):
        with patch.object(target, '_editors', return_value=[(111, (110, 0, False))]), \
                patch.object(target, '_listeners', return_value=[Path('/example')]), \
                patch.object(socket, 'socket') as new:
            for pid, uid in ((111, os.getuid() + 1), (999, os.getuid())):
                sock = new.return_value = Mock()
                sock.getsockopt.return_value = struct.pack('3i', pid, uid, 0)
                with self.assertRaisesRegex(RuntimeError, 'peer'):
                    target.connect(110)
                sock.close.assert_called_once()
