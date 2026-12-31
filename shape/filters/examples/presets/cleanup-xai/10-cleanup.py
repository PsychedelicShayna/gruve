#!/usr/bin/python3 -PS
"""Grok on xAI's API. Your xAI account pays. Edit system-prompt.md beside this file to change the instructions."""
from gruve.post import Conversation, endpoints, prompt, run


async def process(said: str) -> str:
    chat = Conversation(system=prompt("system-prompt.md"))
    chat.append_user(f"<transcript>\n{said.strip()}\n</transcript>")
    reply = await endpoints.XAI_COMPLETIONS.send(chat, model="grok-4.20-0309-non-reasoning")
    # The prompt asks for the text alone. Some answers still have the tags around it.
    return reply.text.strip().removeprefix("<transcript>").removesuffix("</transcript>").strip()


if __name__ == "__main__":
    run(process)
