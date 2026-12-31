"""Reading and changing written-out requests without running the file."""
import ast
import unittest

from . import calls, studio
from .endpoints import Effort, Thinking, Tier

NODE = '''from gruve.post import (
    Conversation,
    Transcript,
    endpoints,
    judges,
)


async def process(said: Transcript) -> Transcript:
    chat = Conversation(system="Fix it.")
    chat.append_user(said.text or "")
    if await judges.ask(endpoints.OPENAI_DECISIONS, "Roleplay?", said.text, model="gpt-6-luna") > .5:
        where = endpoints.OPENROUTER_COMPLETIONS
    else:
        where = endpoints.CODEX_RESPONSES
    await where.send(chat, model="x")
    reply = await endpoints.ANTHROPIC_MESSAGES.send(
        chat,
        model="claude-haiku-5-5",   # the small one
        effort="low",
        cache=True,
    )
    return said.with_text(reply.text)
'''


def found(text):
    tree = ast.parse(text)
    return tree, calls.find(tree)


class Reading(unittest.TestCase):
    def test_only_written_out_calls_are_found_and_every_named_company_is_listed(self):
        tree, (judge, send) = found(NODE)
        self.assertEqual([(c.kind, c.endpoint, c.model) for c in (judge, send)],
                         [("judge", "OPENAI_DECISIONS", "gpt-6-luna"), ("send", "ANTHROPIC_MESSAGES", "claude-haiku-5-5")])
        # The endpoint chosen by a condition has no form, but its companies are still named.
        self.assertEqual(calls.companies(tree), {"OpenAI", "OpenRouter", "Anthropic"})
        self.assertEqual(calls.models(tree), {"openai gpt-6-luna", "anthropic claude-haiku-5-5"})
        self.assertEqual(calls.settings(send, calls.names(tree)),
                         dict(effort=Effort.LOW, thinking=None, tier=None, cache=True))

    def test_every_endpoint_constant_is_text_or_decisions_and_has_a_company(self):
        self.assertEqual(set(calls.TEXT) | set(calls.DECISIONS), set(calls.COMPANIES))
        self.assertFalse(set(calls.TEXT) & set(calls.DECISIONS))

    def test_a_name_with_another_meaning_is_not_the_library(self):
        for text in ("from mine import endpoints\nendpoints.OPENAI_RESPONSES.send(chat, model='a')\n",
                     "from gruve.post import endpoints\nendpoints = mine\nendpoints.OPENAI_RESPONSES.send(chat, model='a')\n",
                     "from gruve.post import endpoints\ndef f(endpoints):\n    endpoints.OPENAI_RESPONSES.send(chat, model='a')\n",
                     "from gruve.post import endpoints\nendpoints.MINE.send(chat, model='a')\n",
                     "from gruve.post import endpoints, judges\njudges.ask(endpoints.OPENAI_RESPONSES, 'q', 't', model='a')\n"):
            self.assertEqual(found(text)[1], [], text)

    def test_settings_are_read_as_enum_members_text_or_unread(self):
        text = ("from gruve.post import Effort, endpoints\nfrom gruve.post.endpoints import Tier as T\n"
                "endpoints.OPENAI_RESPONSES.send(chat, model='a', effort=Effort.HIGH, tier=T.FLEX, thinking=endpoints.Thinking.ADAPTIVE, cache=on())\n")
        tree, (send,) = found(text)
        self.assertEqual(calls.settings(send, calls.names(tree)),
                         dict(effort=Effort.HIGH, thinking=Thinking.ADAPTIVE, tier=Tier.FLEX, cache=calls.UNREAD))
        tree, (send,) = found("from gruve.post import endpoints\nendpoints.OPENAI_RESPONSES.send(chat, model='a', effort='lowest', tier=None)\n")
        self.assertEqual(calls.settings(send, calls.names(tree)), dict(effort=calls.UNREAD, thinking=None, tier=None, cache=False))


class Rewriting(unittest.TestCase):
    def test_a_call_over_several_lines_keeps_its_layout_and_comments(self):
        tree, (judge, send) = found(NODE)
        text = calls.rewrite(NODE, tree, send, endpoint="OPENAI_RESPONSES",
                             changes=dict(model="gpt-6-luna", effort=Effort.MEDIUM, tier=Tier.PRIORITY, cache=False))
        self.assertIn('''    reply = await endpoints.OPENAI_RESPONSES.send(
        chat,
        model="gpt-6-luna",   # the small one
        effort=Effort.MEDIUM, tier=Tier.PRIORITY,
    )
''', text)
        self.assertIn("    judges, Effort, Tier,\n)", text)  # Added to the file's own import line.
        ast.parse(text)
        again, (_, send) = found(text)
        self.assertEqual(calls.settings(send, calls.names(again)),
                         dict(effort=Effort.MEDIUM, thinking=None, tier=Tier.PRIORITY, cache=False))
        self.assertEqual(calls.rewrite(text, again, send), text)

    def test_a_judge_changes_its_endpoint_and_model_only(self):
        tree, (judge, _) = found(NODE)
        text = calls.rewrite(NODE, tree, judge, endpoint="OPENROUTER_DECISIONS", changes=dict(model="typesafe/jev-1.16"))
        self.assertIn('judges.ask(endpoints.OPENROUTER_DECISIONS, "Roleplay?", said.text, model="typesafe/jev-1.16") > .5', text)

    def test_constants_imported_by_name_are_imported_again_under_the_new_name(self):
        text = "from gruve.post.endpoints import OPENAI_RESPONSES\nasync def f(chat):\n    return await OPENAI_RESPONSES.send(chat, model='a', tier='priority')\n"
        tree, (send,) = found(text)
        changed = calls.rewrite(text, tree, send, endpoint="CODEX_RESPONSES", changes=dict(tier=Tier.ULTRAFAST, effort=Effort.LOW))
        self.assertEqual(changed, "from gruve.post.endpoints import OPENAI_RESPONSES, CODEX_RESPONSES, Tier, Effort\nasync def f(chat):\n"
                                  "    return await CODEX_RESPONSES.send(chat, model='a', tier=Tier.ULTRAFAST, effort=Effort.LOW)\n")
        only = "from gruve.post import endpoints as e\ne.OPENAI_RESPONSES.send(model='a')\n"
        tree, (send,) = found(only)
        self.assertEqual(calls.rewrite(only, tree, send, changes=dict(effort=Effort.LOW)).splitlines()[1],
                         "e.OPENAI_RESPONSES.send(model='a', effort=Effort.LOW)")
        self.assertEqual(calls.rewrite(only, tree, send, changes=dict(model=None)).splitlines()[1], "e.OPENAI_RESPONSES.send()")

    def test_text_beyond_ascii_before_the_call_does_not_shift_the_edit(self):
        text = ('from gruve.post import endpoints\nasync def f(chat):\n'
                '    note = "naïve — ça"; return await endpoints.OPENAI_RESPONSES.send(chat, model="a")\n')
        tree, (send,) = found(text)
        self.assertIn('note = "naïve — ça"; return await endpoints.OPENAI_COMPLETIONS.send(chat, model="b \\"q\\"")',
                      calls.rewrite(text, tree, send, endpoint="OPENAI_COMPLETIONS", changes=dict(model='b "q"')))

    def test_the_starters_are_found(self):
        for source, kind, endpoint in ((studio.NEW_MODEL, "send", "OPENAI_RESPONSES"), (studio.MODEL_WITH_PROMPT, "send", "OPENAI_RESPONSES"),
                                       (studio.NEW_SCORE, "judge", "OPENAI_DECISIONS")):
            (call,) = found(source)[1]
            self.assertEqual((call.kind, call.endpoint, call.model), (kind, endpoint, "gpt-6-luna"))
