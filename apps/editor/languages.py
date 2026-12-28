"""What the editor knows about each language. Another project can add its own Language."""
from dataclasses import dataclass
from pathlib import Path

QUERIES = Path(__file__).with_name('queries')


@dataclass(frozen=True)
class Language:
    name: str
    filetype: str | None = None  # What Neovim calls it, for indenting and comments.
    parser: str | None = None    # The Tree-sitter parser that colors it, if one is installed.
    indent: int = 4
    wrap: bool = False           # Prose is wrapped, code is not.
    checked: bool = False        # The language server knows it.


LANGUAGES = {language.name: language for language in (
    Language('text', indent=2, wrap=True),
    Language('markdown', 'markdown', 'markdown', indent=2, wrap=True),
    Language('python', 'python', 'python', checked=True),
    Language('lua', 'lua', 'lua', indent=2),
    Language('shell', 'sh', 'bash'),
    Language('javascript', 'javascript', 'javascript', indent=2),
    Language('rust', 'rust', 'rust'),
    Language('json', 'json', 'json', indent=2),
)}


def read_queries():
    """Our own color queries, for parsers that Neovim ships without any."""
    return {path.stem: path.read_text() for path in QUERIES.glob('*.scm')}
