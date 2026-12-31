"""Turns and conversations are plain objects. Nothing here uses a provider."""
import json
import os
from pathlib import Path
import tempfile
import unittest

from .conversation import Conversation, Role, Turn


class Conversations(unittest.TestCase):
    def test_turns_are_objects_with_fields_and_the_system_prompt_is_not_a_turn(self):
        chat = Conversation(system="Be brief.")
        # Each append returns the conversation, so steps chain. The new turn is chat.turns[-1].
        self.assertIs(chat.append_user("hello").append_assistant("hi", cache=True).append_system("Answer in French."), chat)
        first = chat.turns[0]
        self.assertEqual(chat.system, "Be brief.")
        self.assertEqual([(t.role, t.content, t.cache) for t in chat.turns],
                         [(Role.USER, "hello", False), (Role.ASSISTANT, "hi", True), (Role.SYSTEM, "Answer in French.", False)])
        self.assertIs(chat.turns[0], first)
        self.assertEqual(chat.turns[1].role, "assistant")  # A Role compares equal to its word.
        self.assertEqual(len(chat), 3)

    def test_an_assistant_turn_that_was_never_sent_is_an_ordinary_turn(self):
        chat = Conversation()
        chat.append_user("Review of your last correction")
        chat.append_assistant("Next time keep the product name.")
        chat.turns[-1].meta["from"] = "reviewer"
        self.assertEqual(chat.to_data()[1], {"role": "assistant", "content": "Next time keep the product name.",
                                             "meta": {"from": "reviewer"}})

    def test_plain_data_round_trips_without_the_system_prompt(self):
        chat = Conversation("Old prompt", [Turn(Role.USER, "a", cache=True, meta={"at": 1}), Turn("assistant", "b")])
        data = json.loads(json.dumps(chat.to_data()))
        self.assertEqual(data, [{"role": "user", "content": "a", "cache": True, "meta": {"at": 1}},
                                {"role": "assistant", "content": "b"}])
        again = Conversation.from_data(data, system="New prompt")
        self.assertEqual((again.system, again.turns), ("New prompt", chat.turns))
        self.assertEqual(Conversation.from_data([{"role": "user", "content": "bare"}]).turns[0].content, "bare")

    def test_save_and_load_are_the_same_as_json_and_a_missing_file_is_empty(self):
        with tempfile.TemporaryDirectory() as folder:
            before = os.getcwd()
            os.chdir(folder)
            try:
                self.assertEqual(Conversation.load("memory.json", system="S").turns, [])
                chat = Conversation("S")
                chat.append_user("first")
                chat.save("memory.json")  # A relative path is beside the node, the working directory of a run.
                self.assertEqual(json.loads(Path(folder, "memory.json").read_text()), chat.to_data())
                self.assertEqual(os.listdir(folder), ["memory.json"])
                loaded = Conversation.load("memory.json", system="Another prompt this time")
                self.assertEqual((loaded.system, loaded.turns), ("Another prompt this time", chat.turns))
                Path("memory.json").write_text("{")
                with self.assertRaisesRegex(ValueError, "memory.json is not a saved conversation"):
                    Conversation.load("memory.json")
            finally:
                os.chdir(before)

    def test_a_copy_is_independent(self):
        chat = Conversation("S", [Turn(Role.USER, "a", meta={"k": [1]})])
        other = chat.copy()
        other.append_user("b")
        other.turns[0].meta["k"].append(2)
        other.turns[0].content = "changed"
        self.assertEqual((len(chat), chat.turns[0].content, chat.turns[0].meta), (1, "a", {"k": [1]}))

    def test_wrong_values_say_what_to_write(self):
        with self.assertRaisesRegex(ValueError, "Role.SYSTEM, Role.USER or Role.ASSISTANT, not 'robot'"):
            Turn("robot", "x")
        with self.assertRaisesRegex(TypeError, "content is text, not int"):
            Turn(Role.USER, 3)
        with self.assertRaisesRegex(TypeError, "Append a Turn"):
            Conversation().append("text")
        with self.assertRaisesRegex(ValueError, 'looks like {"role": "user"'):
            Conversation.from_data([{"text": "x"}])
