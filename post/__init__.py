"""The building blocks of a GRUVE post-processor. A node is a Python file with one function:

    from gruve.post import Conversation, Transcript, endpoints

    async def process(said: Transcript) -> Transcript:
        chat = Conversation(system="Fix the spelling. Return only the text.")
        chat.append_user(said.text)
        reply = await endpoints.OPENAI_RESPONSES.send(chat, model="gpt-6-luna")
        return said.with_text(reply.text)

What is here, by what you want to do:

  Say where a request goes     endpoints.ANTHROPIC_MESSAGES, OPENAI_RESPONSES, OPENAI_COMPLETIONS,
                               CODEX_RESPONSES, OPENROUTER_COMPLETIONS, OPENROUTER_RESPONSES,
                               XAI_COMPLETIONS
                               MessagesEndpoint, ResponsesEndpoint, CompletionsEndpoint for a server of your own
  Say what is sent             Conversation, Turn, Role
  Keep it between dictations   chat.save, Conversation.load, lock
  See it before it goes        Request, from endpoint.request(chat, model=...)
  Read what came back          Reply, Usage
  Choose settings              Effort, Thinking, Tier, Speed (checked before the request: Unsupported)
  Ask a yes-or-no question     judges.ask, ask_all, pick_one, pick_several, rank
  Receive and return           str, Transcript, or any type you annotate. A class with fields has one output per field
  Wire nodes into a graph      source, node, paste, graph, run
  Run things side by side      race, fastest, defer
  Read a prompt file           prompt

`post/README.md` has a worked example for each of these.
"""
from . import endpoints, judges
from .concurrent import defer, fastest, race
from .conversation import Conversation, Role, Turn, lock
from .diagram import Graph, graph, node, paste, source
from .endpoints import (Anonymous, CompletionsEndpoint, DecisionEndpoint, Effort, Endpoint, Incomplete, Key,
                        MessagesEndpoint, NoSignIn, PostError, Protocol, Refused, Reply, Request, ResponsesEndpoint,
                        SignIn, Speed, Thinking, Tier, TokenCommand, Unreachable, Unsupported, Usage)
from .judges import Pick
from .prompts import prompt
from .runtime import run
from .transcript import NodeError, Transcript

__all__ = [
    "Transcript", "NodeError",
    "Conversation", "Turn", "Role", "lock",
    "endpoints", "Endpoint", "Protocol", "MessagesEndpoint", "ResponsesEndpoint", "CompletionsEndpoint",
    "DecisionEndpoint", "SignIn", "Key", "TokenCommand", "Anonymous",
    "Request", "Reply", "Usage", "Effort", "Thinking", "Tier", "Speed",
    "PostError", "Unsupported", "Refused", "Incomplete", "Unreachable", "NoSignIn",
    "judges", "Pick",
    "prompt", "race", "fastest", "defer",
    "Graph", "graph", "node", "paste", "run", "source",
]
