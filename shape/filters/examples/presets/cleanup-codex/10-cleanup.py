#!/usr/bin/python3 -PS
"""Luna at the address Codex uses. Your ChatGPT subscription pays. Edit system-prompt.md beside this file to change the instructions."""
from gruve.post import Conversation, Effort, endpoints, prompt, run


async def process(said: str) -> str:
    chat = Conversation(system=prompt("system-prompt.md"))
    chat.append_user(f"<transcript>\n{said.strip()}\n</transcript>")
    reply = await endpoints.CODEX_RESPONSES.send(chat, model="gpt-6-luna", effort=Effort.LOW)
    # The prompt asks for the text alone. Some answers still have the tags around it.
    return reply.text.strip().removeprefix("<transcript>").removesuffix("</transcript>").strip()


if __name__ == "__main__":
    run(process)
