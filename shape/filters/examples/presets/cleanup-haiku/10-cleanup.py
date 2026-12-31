#!/usr/bin/python3 -PS
"""Haiku on the Anthropic API. Edit system-prompt.md beside this file to change the instructions."""
from gruve.post import Conversation, Effort, Thinking, endpoints, prompt, run


async def process(said: str) -> str:
    chat = Conversation(system=prompt("system-prompt.md"))
    chat.append_user(f"<transcript>\n{said.strip()}\n</transcript>")
    reply = await endpoints.ANTHROPIC_MESSAGES.send(chat, model="claude-haiku-5-5", effort=Effort.LOW, thinking=Thinking.DISABLED)
    # The prompt asks for the text alone. Some answers still have the tags around it.
    return reply.text.strip().removeprefix("<transcript>").removesuffix("</transcript>").strip()


if __name__ == "__main__":
    run(process)
