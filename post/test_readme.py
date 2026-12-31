"""Every example in README.md is a real file here, run by the real runtime against a stand-in provider."""
import asyncio
import json
import os
from pathlib import Path
import re
import tempfile
import time
import unittest
from unittest.mock import patch

from . import Transcript, calls, endpoints, signature, syntax
from .runtime import Runtime
from .stand_in import StandIn

README = Path(__file__).with_name("README.md").read_text(encoding="utf-8")
FILES = dict(re.findall(r"<!-- file: (\S+) -->\n```python\n(.*?)```", README, re.S))
EXAMPLE = FILES["cleaner/clean.py"]
GRAPH = FILES["cleaner/main.graph.py"]
OPENAI_URL, ANTHROPIC_URL = "https://api.openai.com/v1/responses", "https://api.anthropic.com/v1/messages"


class Examples(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.addCleanup(os.chdir, os.getcwd())

    def folder(self, name, **extra):
        """Write the example's files as the README has them. A run starts in the folder."""
        folder = self.root / name
        folder.mkdir()
        for path, source in FILES.items():
            if path.startswith(name + "/"):
                (folder / path.split("/")[1]).write_text(source)
        for file, text in {"system-prompt.md": "Clean it up.", **extra}.items():
            (folder / file).write_text(text)
        if not (folder / "main.graph.py").exists():
            (folder / "main.graph.py").write_text(GRAPH)
        os.chdir(folder)
        return folder

    async def run_folder(self, folder, words="teh words"):
        engine = Runtime(self.root)
        async with asyncio.timeout(5):
            return await engine.evaluate(folder / "main.graph.py", Transcript(words))

    def test_every_marked_block_is_python_with_a_readable_signature_or_a_drawable_graph(self):
        self.assertEqual(len(FILES), 18)
        for name, source in FILES.items():
            with self.subTest(name=name):
                if name.endswith("main.graph.py"):
                    syntax.read(source)
                else:
                    self.assertEqual(signature.read(source).problem, "")

    def test_the_endpoint_table_is_what_the_endpoints_print(self):
        table = README.split("<!-- endpoints -->")[1].split("<!-- /endpoints -->")[0]
        rows = [tuple(cell.strip().strip("`") for cell in line.strip("|").split("|")) for line in table.strip().splitlines()[2:]]
        printed = []
        for name, endpoint in {**calls.TEXT, **calls.DECISIONS}.items():
            signin = str(endpoint).rsplit(" · paid by ", 1)[1]
            printed.append((f"endpoints.{name}", endpoint.url, endpoint.protocol.value, signin))
        self.assertEqual(rows, printed)

    def test_the_settings_table_is_what_the_endpoints_take(self):
        from typing import get_type_hints
        shared = set(get_type_hints(endpoints.Settings))
        for name, endpoint in calls.TEXT.items():
            row = next(line for line in README.splitlines() if line.startswith(f"| `{name}` |") and "endpoints." not in line)
            cells = [cell.strip() for cell in row.strip("|").split("|")]
            for key, cell in zip(("effort", "thinking", "tier", "speed"), cells[1:]):
                want = {item.name for item in endpoint.takes(key)}
                found = set(re.findall(r"`(\w+)`", cell))
                self.assertEqual(found or ({item.name for item in endpoints.Effort} if cell == "all seven" else set()), want, (name, cell))
            others = set(get_type_hints(endpoint.Settings)) - shared - {"effort", "thinking", "tier", "speed"}
            self.assertEqual(set(re.findall(r"`(\w+)`", cells[5])), others, name)
        for key in shared:
            self.assertIn(f"| `{key}=` |", README)

    def test_the_errors_quoted_are_the_errors_raised(self):
        from .catalog_fixture import listed
        listed(self)
        for settings in (dict(tier=endpoints.Tier.FLEX), dict(store=True)):
            with self.assertRaises(endpoints.Unsupported) as error:
                endpoints.CODEX_RESPONSES.check(model="gpt-6-luna", **settings)
            self.assertIn("\n" + str(error.exception) + "\n", README)
        with self.assertRaises(endpoints.Unsupported) as error:
            endpoints.ANTHROPIC_MESSAGES.check(model="claude-opus-5-5", thinking=endpoints.Thinking.DISABLED)
        self.assertIn("\n" + str(error.exception) + "\n", README)

    def test_the_printed_endpoint_and_request_are_what_print_shows(self):
        from .conversation import Conversation
        self.assertIn("\n" + str(endpoints.CODEX_RESPONSES) + "\n", README)
        chat = Conversation(system="Fix the spelling. Return only the text.").append_user("teh cat")
        request = endpoints.ANTHROPIC_MESSAGES.request(chat, model="claude-opus-5-5", effort=endpoints.Effort.LOW)
        self.assertIn("```text\n" + str(request) + "\n```", README)

    async def test_1_the_cleaner_sends_the_prompt_file_and_one_user_turn(self):
        folder = self.folder("cleaner")
        with StandIn("The words.") as provider:
            result = await self.run_folder(folder)
        self.assertEqual(result.delivery, "The words.")
        request, = provider.requests
        self.assertEqual((request.url, request.model, request.system, request.turns),
                         (OPENAI_URL, "gpt-6-luna", "Clean it up.", [("user", "teh words")]))
        self.assertEqual(request.body["reasoning"], {"effort": "low"})

    async def test_2_memory_is_a_file_and_the_second_dictation_sends_the_first(self):
        folder = self.folder("memory")
        with StandIn(lambda request: f"Answer {len(request.turns)}.") as provider:
            await self.run_folder(folder, "first")
            result = await self.run_folder(folder, "second")
        self.assertEqual(result.delivery, "Answer 3.")
        self.assertEqual(provider.requests[1].turns, [("user", "first"), ("assistant", "Answer 1."), ("user", "second")])
        self.assertEqual(provider.requests[1].body["cache_control"], {"type": "ephemeral"})
        self.assertEqual(provider.requests[1].system, "Clean it up.")
        saved = json.loads((folder / "memory.json").read_text())
        self.assertEqual([turn["role"] for turn in saved], ["user", "assistant"] * 2)
        (folder / "memory.json").unlink()  # Delete the file to forget.
        with StandIn("Fresh.") as provider:
            await self.run_folder(folder, "third")
        self.assertEqual(provider.requests[0].turns, [("user", "third")])

    async def test_2_the_same_memory_in_a_file_of_your_own_forgets_when_old(self):
        folder = self.folder("memory-json")
        with StandIn(lambda request: f"Answer {len(request.turns)}.") as provider:
            await self.run_folder(folder, "first")
            await self.run_folder(folder, "second")
            self.assertEqual(len(provider.requests[1].turns), 3)
            state = json.loads((folder / "state.json").read_text())
            self.assertEqual(len(state["turns"]), 4)
            state["saved"] = time.time() - 4000
            (folder / "state.json").write_text(json.dumps(state))
            await self.run_folder(folder, "an hour later")
        self.assertEqual(provider.requests[2].turns, [("user", "an hour later")])

    async def test_2_inside_one_dictation_a_conversation_is_just_an_object(self):
        folder = self.folder("memory-in-run")
        with StandIn(lambda request: f"Answer {len(request.turns)}.") as provider:
            result = await self.run_folder(folder)
        self.assertEqual(result.delivery, "Answer 3.")
        self.assertEqual([turn[0] for turn in provider.requests[1].turns], ["user", "assistant", "user"])
        self.assertEqual(sorted(path.name for path in folder.iterdir() if path.suffix == ".json"), [])

    async def test_3_the_system_prompt_follows_the_condition(self):
        folder = self.folder("by-condition", **{"terminal.md": "Write a shell command.", "prose.md": "Write prose."})
        with StandIn("ok") as provider:
            await self.run_folder(folder, "Terminal list the files")
            await self.run_folder(folder, "Dear Sam")
        self.assertEqual([(r.system, r.turns) for r in provider.requests],
                         [("Write a shell command.", [("user", "list the files")]), ("Write prose.", [("user", "Dear Sam")])])

    async def check_race(self, folder):
        def delay(request):
            # The winner also waits a little, so that every request has started before the race ends.
            return {"chatgpt.com": .3, "api.openai.com": .05, "openrouter.ai": .3}[request.url.split("/")[2]]
        with StandIn(lambda request: "from " + request.url.split("/")[2], delay=delay) as provider:
            result = await self.run_folder(folder)
        self.assertEqual(result.delivery, "from api.openai.com")
        self.assertEqual({(r.url.split("/")[2], r.model) for r in provider.requests},
                         {("chatgpt.com", "gpt-6-luna"), ("api.openai.com", "gpt-6-luna"), ("openrouter.ai", "openai/gpt-6-luna")})
        self.assertEqual(len({(r.system, tuple(r.turns)) for r in provider.requests}), 1)
        return result

    async def test_4_three_endpoints_get_the_same_turn_and_the_fastest_pastes(self):
        result = await self.check_race(self.folder("fastest"))
        self.assertEqual(result.values[0].data["winner"], "OPENAI_RESPONSES")
        # One of them refusing does not lose the race for the others.
        os.chdir(self.root)
        with StandIn(lambda request: (500, "down") if "api.openai.com" in request.url else "slow but there", delay=.01):
            self.assertEqual((await self.run_folder(self.root / "fastest")).delivery, "slow but there")

    async def test_4_when_nobody_answers_the_words_are_kept(self):
        folder = self.folder("fastest-or-original")
        with StandIn("Cleaned.", delay=.02):
            self.assertEqual((await self.run_folder(folder)).delivery, "Cleaned.")
        with StandIn("late", delay=3):
            self.assertEqual((await self.run_folder(folder)).delivery, "teh words")
        with StandIn(lambda request: (500, "down")):
            self.assertEqual((await self.run_folder(folder)).delivery, "teh words")

    async def test_4_the_same_race_as_one_step(self):
        result = await self.check_race(self.folder("fastest-step"))
        self.assertEqual(result.values[0].data["winner"], "OPENAI_RESPONSES")

    async def test_4_the_same_race_as_wires(self):
        folder = self.folder("fastest-wired")
        for name, endpoint, model in (("codex", "CODEX_RESPONSES", "gpt-6-luna"), ("openai", "OPENAI_RESPONSES", "gpt-6-luna"),
                                      ("openrouter", "OPENROUTER_COMPLETIONS", "openai/gpt-6-luna")):
            source = EXAMPLE.replace("endpoints.OPENAI_RESPONSES", "endpoints." + endpoint).replace('"gpt-6-luna"', f'"{model}"')
            (folder / f"{name}.py").write_text(source)
        await self.check_race(folder)

    async def test_5_the_judge_decides_and_the_node_picks_the_endpoint(self):
        folder = self.folder("judge-route", **{"roleplay.md": "Stay in the story."})
        for score, url, model, system in ((.9, "https://openrouter.ai/api/v1/chat/completions", "anthropic/claude-opus-5.6", "Stay in the story."),
                                          (.1, OPENAI_URL, "gpt-6-luna", "Clean it up.")):
            with StandIn("ok", score=score) as provider:
                result = await self.run_folder(folder, "I draw my sword")
            judge, text = provider.requests
            self.assertEqual((judge.url, judge.model, judge.text), ("https://openrouter.ai/api/v1/decisions", "typesafe/jev-1.16", "I draw my sword"))
            self.assertEqual(list(judge.questions.values()), ["Is the speaker playing a character in a story?"])
            self.assertEqual((text.url, text.model, text.system), (url, model, system))
            self.assertEqual(result.values[0].data["roleplay"], score)

    async def test_5_the_same_decision_as_two_wires_runs_one_branch(self):
        folder = self.folder("judge-wired")
        self.assertEqual(signature.read(FILES["judge-wired/route.py"]).outputs, ("roleplay", "other"))
        (folder / "story.py").write_text(EXAMPLE.replace('"gpt-6-luna"', '"story-model"'))
        (folder / "plain.py").write_text(EXAMPLE.replace('"gpt-6-luna"', '"plain-model"'))
        for score, model in ((.9, "story-model"), (.1, "plain-model")):
            with StandIn("ok", score=score) as provider:
                result = await self.run_folder(folder)
            self.assertEqual([r.model for r in provider.requests], ["typesafe/jev-1.16", model])
            self.assertEqual(result.delivery, "ok")

    async def test_5_the_other_judges_shown_return_what_the_text_says(self):
        from . import judges
        with StandIn(score=lambda request, name, question: .93 if "programming" in question else .02):
            pick = await judges.pick_one(endpoints.OPENAI_DECISIONS, {"cooking": "Something about cooking", "code": "Something about programming"},
                                         "def f(): pass", model="gpt-6-luna")
        self.assertEqual((pick.name, pick.score, pick.scores), ("code", .93, {"cooking": .02, "code": .93}))

    async def test_6_the_raw_request_is_built_changed_and_sent(self):
        folder = self.folder("raw")
        with StandIn("Fast.") as provider:
            result = await self.run_folder(folder)
        request, = provider.requests
        self.assertEqual((request.url, request.body["speed"], request.headers["anthropic-beta"]),
                         (ANTHROPIC_URL, "fast", "fast-mode-2026-02-01"))
        self.assertEqual((request.model, request.system, request.turns), ("claude-opus-5-5", "Clean it up.", [("user", "teh words")]))
        self.assertEqual(result.delivery, "Fast.")
        seen = (folder / "last-request.txt").read_text()
        self.assertTrue(seen.startswith("POST https://api.anthropic.com/v1/messages\nsign-in: the saved anthropic key\n"))
        self.assertIn('"speed": "fast"', seen)
        self.assertNotIn("stand-in", seen)

    async def test_7_her_own_request_chooses_the_endpoint(self):
        folder = self.folder("by-usage")

        class Answer:
            def __init__(self, used):
                self.used = used

            def __enter__(self):
                return self

            def __exit__(self, *_):
                return False

            def read(self, *_):
                return json.dumps({"rate_limit": {"primary_window": {"used_percent": self.used}}}).encode()

        for used, url in ((11, "https://chatgpt.com/backend-api/codex/responses"), (97, OPENAI_URL), (OSError("offline"), OPENAI_URL)):
            opened = patch("urllib.request.urlopen", side_effect=[used] if isinstance(used, OSError) else None,
                           return_value=None if isinstance(used, OSError) else Answer(used))
            with StandIn("ok") as provider, opened as urlopen:
                await self.run_folder(folder)
            self.assertEqual(provider.requests[0].url, url)
            asked = urlopen.call_args.args[0]
            self.assertEqual(asked.full_url, "https://chatgpt.com/backend-api/wham/usage")
            self.assertTrue(asked.get_header("Authorization").startswith("Bearer "))

    async def test_8_every_tenth_dictation_a_reviewer_writes_advice_into_the_fast_models_memory(self):
        folder = self.folder("reviewer", **{"reviewer.md": "Review these corrections."})

        def answer(request):
            return "Keep product names." if request.model == "claude-opus-5-6" else "Cleaned."
        with StandIn(answer) as provider:
            for index in range(9):
                await self.run_folder(folder, f"take {index + 1}")
            self.assertEqual({r.model for r in provider.requests}, {"claude-haiku-5-5"})
            self.assertEqual((folder / "count.txt").read_text(), "9")
            result = await self.run_folder(folder, "take 10")
            self.assertEqual(result.delivery, "Cleaned.")  # The reviewer never touches the paste.
            review = provider.requests[-1]
            self.assertEqual((review.model, review.system, review.body["output_config"]["effort"]),
                             ("claude-opus-5-6", "Review these corrections.", "high"))
            self.assertIn("user: take 10\n\nassistant: Cleaned.", review.turns[0][1])
            saved = json.loads((folder / "memory.json").read_text())
            self.assertEqual([turn["content"] for turn in saved[-2:]],
                             ["A reviewer read your last corrections. This is its advice:\nKeep product names.",
                              "Understood. I will follow that advice from now on."])
            await self.run_folder(folder, "take 11")
        fast = provider.requests[-1]
        self.assertEqual(fast.model, "claude-haiku-5-5")
        self.assertEqual(fast.turns[-3:], [("user", saved[-2]["content"]), ("assistant", saved[-1]["content"]), ("user", "take 11")])

    async def test_a_prompt_file_that_is_missing_is_named_with_what_to_do(self):
        folder = self.folder("cleaner")
        (folder / "system-prompt.md").unlink()
        with StandIn() as provider, self.assertRaises(ExceptionGroup) as caught:
            await self.run_folder(folder, "words")
        error = caught.exception
        while isinstance(error, ExceptionGroup):
            error = error.exceptions[0]
        self.assertEqual(str(error),
                         'clean.py reads system-prompt.md, and there is no such file in cleaner/. Create it, '
                         'or write the text in the code: Conversation(system="...").')
        self.assertEqual(provider.requests, [])

    async def test_8_whoever_comes_second_to_a_locked_file_waits_and_no_turn_is_lost(self):
        from . import Conversation, lock
        folder = Path(self.enterContext(tempfile.TemporaryDirectory()))
        file, order = folder / "memory.json", []

        async def writer(name, pause):
            async with lock(file):
                order.append(name + " in")
                chat = Conversation.load(file)
                await asyncio.sleep(pause)   # A request to a model, during which the other one arrives.
                chat.append_user(name).save(file)
                order.append(name + " out")
        await asyncio.gather(writer("cleaner", .05), writer("reviewer", 0))
        self.assertEqual(order, ["cleaner in", "cleaner out", "reviewer in", "reviewer out"])
        self.assertEqual([turn.content for turn in Conversation.load(file).turns], ["cleaner", "reviewer"])
        with self.assertRaises(RuntimeError):
            async with lock(file):
                raise RuntimeError("an error inside the block")
        async with asyncio.timeout(1):       # The error let go of the lock.
            async with lock(file):
                pass
