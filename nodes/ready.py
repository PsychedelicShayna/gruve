"""Built-in nodes that are made of nodes. In the editor each opens as a graph, and a copy of it can be made one's own."""
from __future__ import annotations

from dataclasses import replace

from .build import NODES, REGISTRY, Flow, outputs
from .code import write
from .prelude import (
    Endpoint, append, append_user, ask, load_json, request, save_json, strip, template, turn_text,
)


def ready(group, title, noun, **kinds):
    """Put a graph among the built-in nodes. `kinds` chooses the editor of a property, as in the prelude."""
    def wrap(function):
        made = Flow(function, title=title)
        text = write(made.graph, made.specs)
        fields = tuple(replace(item, kind=kinds.get(item.name, item.kind)) for item in made.spec.fields)
        made.spec = replace(made.spec, group=group, noun=noun, fields=fields, source=text[text.index("def "):].strip())
        REGISTRY[made.spec.id], NODES[made.spec.id] = made.spec, made
        return made
    return wrap


@ready("Models", "Ask and Remember", "remembered", file="file")
def converse(endpoint: Endpoint, text: str, system: str | None = None, *, file: str = "conversation.json") -> dict:
    """Ask a model with everything that was said before, and keep both turns in a file."""
    asked = append_user(load_json(file=file), text)
    reply = request(endpoint, asked, system)
    conversation = append(asked, reply)
    save_json(conversation, file=file)
    return outputs(answer=turn_text(reply), conversation=conversation)


@ready("Models", "Rewrite", "reworded", instructions="long")
def rewrite(endpoint: Endpoint, text: str, *,
            instructions: str = "Correct the spelling and the punctuation. Reply with the corrected text and nothing else.") -> dict:
    """Have a model change a text as the instructions say."""
    return outputs(text=strip(ask(endpoint, text, instructions)))


@ready("Models", "Translate", "translated")
def translate(endpoint: Endpoint, text: str, *, language: str = "English") -> dict:
    """Have a model translate a text."""
    system = template(language, text="Translate everything you are given into {1}. Reply with the translation and nothing else.")
    return outputs(text=strip(ask(endpoint, text, system)))
