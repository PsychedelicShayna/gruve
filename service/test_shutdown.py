"""A subscribed indicator must not prevent controller shutdown."""
import asyncio
import json
import tempfile
import unittest
from pathlib import Path
from .controller import Controller


class ShutdownTest(unittest.IsolatedAsyncioTestCase):
    async def test_shutdown_with_connected_indicator(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            controller = Controller({'engines': {}}, root/'run', root/'state', root/'home')
            serving = asyncio.create_task(controller.serve())
            writer = command_writer = None
            try:
                async with asyncio.timeout(3):
                    while not (root/'run/control.sock').exists():
                        await asyncio.sleep(.01)
                reader, writer = await asyncio.open_unix_connection(str(root/'run/control.sock'))
                writer.write(b'{"command":"subscribe"}\n')
                await writer.drain()
                self.assertEqual(json.loads(await reader.readline())['state'], 'idle')
                command_reader, command_writer = await asyncio.open_unix_connection(str(root/'run/control.sock'))
                command_writer.write(b'{"command":"shutdown"}\n')
                await command_writer.drain()
                self.assertTrue(json.loads(await command_reader.readline())['ok'])
                await asyncio.wait_for(serving, 3)
                self.assertFalse((root/'run/control.sock').exists())
                # Drain snapshots, then observe server-side EOF without closing the indicator first.
                async with asyncio.timeout(3):
                    while await reader.readline():
                        pass
            finally:
                if writer:
                    writer.close()
                    await writer.wait_closed()
                if command_writer:
                    command_writer.close()
                    await command_writer.wait_closed()
                if not serving.done():
                    serving.cancel()
                    await asyncio.gather(serving, return_exceptions=True)


if __name__ == '__main__':
    unittest.main()
