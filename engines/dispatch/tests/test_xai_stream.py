"""xAI speech starts with the first sentence and stays in order. No network or player."""
import io
import os
from pathlib import Path
import sys
import tempfile
import threading
import unittest
from unittest.mock import patch

from bnuuy_voice import __main__ as voice
from bnuuy_voice import xai_tts

PAGE = 'The first sentence is short but not tiny. ' + 'Later sentences carry on for a while, so they fill several pieces. ' * 40


def wav(pcm, declared=0x7fffffff, form=xai_tts._FORMAT):
    return (b'RIFF' + (declared + 36 & 0xffffffff).to_bytes(4, 'little') + b'WAVEfmt ' + (16).to_bytes(4, 'little')
            + form + b'data' + declared.to_bytes(4, 'little') + pcm)


class Response:
    """Hands out its body a few bytes at a time, like a slow connection."""

    def __init__(self, body, step=7, length=None):
        self.body, self.step, self.length = io.BytesIO(body), step, length

    def read1(self, size):
        return self.body.read(min(size, self.step))


class PieceTests(unittest.TestCase):
    def test_pieces_grow_and_lose_nothing(self):
        pieces = xai_tts.pieces(PAGE)
        self.assertEqual(pieces[0], 'The first sentence is short but not tiny.')
        self.assertEqual(' '.join(pieces), PAGE.strip())
        self.assertEqual([len(p) for p in pieces[:-1]], sorted(len(p) for p in pieces[:-1]))
        self.assertLess(max(map(len, pieces)), 1300)

    def test_only_sentence_ends_split(self):
        opening = 'This opening is long enough to stand alone, or so Dr. Jones and J. Smith say, e.g. here'
        self.assertEqual(xai_tts.pieces(opening + '. Next.'), [opening + '.', 'Next.'])
        self.assertEqual(xai_tts.pieces(f'“{opening}.” Next.'), [f'“{opening}.”', 'Next.'])
        self.assertEqual(xai_tts.pieces('Short. Texts stay whole.'), ['Short. Texts stay whole.'])
        for abbreviation in ('the parcel is in room No. 5 of the building', 'and we meet at 5 p.m. tomorrow'):
            text = f'This opening is long enough, {abbreviation}'
            self.assertEqual(xai_tts.pieces(text + '. Next.'), [text + '.', 'Next.'])
        # Line breaks inside a piece reach the provider; it pauses at them.
        self.assertEqual(xai_tts.pieces('- one\n- two\n- three'), ['- one\n- two\n- three'])

    def test_wrapped_lines_stay_together(self):
        wrapped = 'This paragraph was wrapped by a terminal in the middle\nof its only sentence. Then another.'
        self.assertEqual(xai_tts.pieces(wrapped), [wrapped.removesuffix(' Then another.'), 'Then another.'])
        items = ['- a list item without any stop at its end', '- another item']
        self.assertEqual(xai_tts.pieces('\n'.join(items)), items)
        self.assertEqual(xai_tts.pieces('\n\n'.join(items)), items)
        steps = ['Follow these steps to prepare the new machine:', '1. Install the packages that are listed in the manual.',
                 '  2. Restart it']
        self.assertEqual(xai_tts.pieces('\n'.join(steps[:2])), steps[:2])
        self.assertEqual(xai_tts.pieces('\n'.join(steps[1:])), [steps[1], '2. Restart it'])
        # Without any sentence end, speech must still not wait for everything.
        self.assertGreater(len(xai_tts.pieces('words without a stop\n' * 100)), 2)

    def test_no_piece_is_symbols_alone(self):
        sentence = 'A first sentence that is long enough to stand alone.'
        for text in (sentence + ' 👍', sentence + '\n\n---', '=' * 60 + '\n\n' + sentence):
            self.assertEqual(xai_tts.pieces(text), [text])


class PcmTests(unittest.TestCase):
    def test_open_ended_and_exact_lengths(self):
        for declared in (0x7fffffff, 0xffffffff, 10):
            chunks = list(xai_tts._pcm(Response(wav(bytes(range(10)), declared))))
            self.assertEqual(b''.join(chunks), bytes(range(10)))
            self.assertTrue(all(len(chunk) % 2 == 0 for chunk in chunks))
        # Anything after the declared audio is not audio.
        self.assertEqual(b''.join(xai_tts._pcm(Response(wav(b'abcd', 2) + b'LIST'))), b'ab')
        # Nor is text before it that happens to contain the word.
        note = b'JUNK' + (16).to_bytes(4, 'little') + b'metadata\2\0\0\0xxxx'
        self.assertEqual(b''.join(xai_tts._pcm(Response(wav(b'abcd').replace(b'fmt ', note + b'fmt ')))), b'abcd')
        body = wav(b'abcd', 4)
        self.assertEqual(b''.join(xai_tts._pcm(Response(body + b'LIST', step=len(body), length=4))), b'abcd')

    def test_bad_bodies_fail(self):
        stereo = xai_tts._FORMAT[:2] + b'\2\0' + xai_tts._FORMAT[4:]
        cases = [(wav(b'abcd', 6), None, 'incomplete'), (wav(b'abc'), None, 'incomplete'), (wav(b''), None, 'incomplete'),
                 (wav(b'abcd'), 3, 'incomplete'), (wav(b'abcd', form=stereo), None, 'another format'),
                 (b'<html>', None, 'invalid WAV')]
        for body, length, reason in cases:
            with self.subTest(body=body), self.assertRaisesRegex(xai_tts.XaiTtsError, reason):
                list(xai_tts._pcm(Response(body, length=length)))


class StreamTests(unittest.TestCase):
    def setUp(self):
        self.enterContext(patch.object(xai_tts, '_token', return_value='fixture'))
        self.enterContext(patch.object(xai_tts.http.client, 'HTTPSConnection'))

    def test_first_sentence_plays_before_the_rest_is_ready(self):
        pieces, release = xai_tts.pieces(PAGE), threading.Event()
        self.addCleanup(release.set)

        def answer(connection, token, path, payload):
            index = pieces.index(payload['text'])
            if index:
                self.assertTrue(release.wait(10))
            return Response(wav(bytes([index, 0])))

        with patch.object(xai_tts, '_open', side_effect=answer):
            audio = xai_tts.stream(PAGE, 'ara')
            self.assertEqual(next(audio), b'\0\0')
            release.set()
            self.assertEqual(b''.join(audio), b''.join(bytes([n, 0]) for n in range(1, len(pieces))))

    def test_a_later_failure_comes_after_the_audio_before_it(self):
        pieces = xai_tts.pieces(PAGE)

        def answer(connection, token, path, payload):
            if payload['text'] == pieces[1]:
                raise ConnectionResetError('private detail')
            return Response(wav(b'ok'))

        with patch.object(xai_tts, '_open', side_effect=answer):
            audio = xai_tts.stream(PAGE, 'ara')
            self.assertEqual(next(audio), b'ok')
            with self.assertRaisesRegex(xai_tts.XaiTtsError, '^xAI TTS transport failed$'):
                list(audio)

    def test_nothing_more_is_requested_after_a_failure(self):
        pieces, asked = xai_tts.pieces(PAGE), []
        second, release = threading.Event(), threading.Event()
        self.assertGreater(len(pieces), 3)
        self.addCleanup(release.set)

        def answer(connection, token, path, payload):
            asked.append(payload['text'])
            if payload['text'] == pieces[0]:
                self.assertTrue(release.wait(10))
                return Response(wav(b'ok'))
            second.set()
            raise ConnectionResetError

        with patch.object(xai_tts, '_open', side_effect=answer):
            before = set(threading.enumerate())
            audio, heard = xai_tts.stream(PAGE, 'ara'), []
            reader = threading.Thread(target=lambda: heard.append(next(audio)))
            reader.start()
            self.assertTrue(second.wait(10))
            # The failing thread leaves; the other still waits for the first piece.
            for thread in set(threading.enumerate()) - before - {reader}:
                thread.join(0.3)
            release.set()
            reader.join(10)
            with self.assertRaises(xai_tts.XaiTtsError):
                list(audio)
        self.assertEqual((heard, sorted(asked)), ([b'ok'], sorted(pieces[:2])))

    def test_a_connection_that_cannot_be_made_is_reported(self):
        xai_tts.http.client.HTTPSConnection.side_effect = OSError('private detail')
        with self.assertRaisesRegex(xai_tts.XaiTtsError, '^xAI TTS transport failed$'):
            list(xai_tts.stream('Text.', 'ara'))


class PlayTests(unittest.TestCase):
    def play(self, chunks, code=0):
        with tempfile.TemporaryDirectory() as directory:
            folder = Path(directory)
            player = folder / 'mpv'
            player.write_text(f'#!{sys.executable}\nimport sys\nopen({str(folder / "heard")!r}, "wb")'
                              f'.write(sys.stdin.buffer.read())\nsys.exit({code})\n')
            player.chmod(0o755)
            with patch.dict(os.environ, PATH=directory), patch.object(xai_tts, 'stream', return_value=chunks):
                try:
                    voice.play_xai('text', 'ara', folder / 'playing')
                finally:
                    self.heard = (folder / 'heard').read_bytes()
                    self.playing = (folder / 'playing').exists()

    def test_audio_reaches_the_player(self):
        self.play(iter([b'ab', b'cd']))
        self.assertEqual((self.heard, self.playing), (b'abcd', True))

    def test_failures_are_reported_after_playing_what_arrived(self):
        def broken():
            yield b'ab'
            raise xai_tts.XaiTtsError('xAI TTS HTTP 500')

        with self.assertRaisesRegex(xai_tts.XaiTtsError, 'HTTP 500'):
            self.play(broken())
        self.assertEqual(self.heard, b'ab')
        with self.assertRaisesRegex(RuntimeError, 'mpv exited 2'):
            self.play(iter([b'ab']), code=2)


if __name__ == '__main__':
    unittest.main()
