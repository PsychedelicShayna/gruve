"""What a filter runs: its executables in order, or the stages its chain names.

A preset is a folder of executables, run in lexicographic filename order unless
.chain.json specifies a chain, or a single executable. Each stage reads text on
stdin and writes text to stdout. Hidden and non-executable files are not stages.
"""
from dataclasses import dataclass
from pathlib import Path

from ...core.files import executable


def check_alias(link, target):
    """The suffix decides between acting and pasting, so a link may not change it."""
    if (link.suffix == '.action') != (target.suffix == '.action'):
        raise ValueError(f'{link.name} must keep the .action suffix of the file it links to')


def post_entry(target: Path):
    """Find the actual Python entry. Never run a graph through the legacy stdout chain."""
    if target.name.endswith(".post.py") and target.is_file():
        return target
    if target.is_dir():
        main = target / "main.post.py"
        if main.is_symlink():
            raise ValueError("The main.post.py entry must be a regular file.")
        if main.is_file():
            if not executable(main):
                raise ValueError("Make main.post.py executable to use this post-processor.")
            if any(not p.name.startswith(".") and not p.name.endswith(".post.py") and executable(p)
                   for p in target.iterdir()):
                raise ValueError("Keep main.post.py as the only executable. Wire other functions in the graph.")
            return main
    return None


def legacy_stages(target: Path) -> tuple[Path, ...]:
    """Resolve a preset, rejecting misplaced or disabled terminal actions."""
    if target.is_dir():
        files = sorted(p for p in target.iterdir() if not p.name.startswith('.'))
        stages = tuple(p for p in files if not p.name.endswith(".post.py") and executable(p))
        if any(p.suffix == '.action' and not executable(p) for p in files):
            raise ValueError('action stage must be executable')
    elif executable(target):
        stages = (target,)
    else:
        raise ValueError(f'{target} is not a directory or executable')
    for path in stages:
        check_alias(path, path.resolve())
    if any(p.suffix == '.action' for p in stages[:-1]):
        raise ValueError('an action must be the last stage of its filter')
    return stages


@dataclass(frozen=True)
class Luna:
    """Per-recording opt-in. The controller runs this stage as speech arrives."""
    mode: str
    repairs: bool
    context: bool
    suffix = ''

    @property
    def name(self):
        return 'Luna · OpenAI · ' + ('Preview' if self.mode == 'preview' else 'Apply')

    def disclosure(self):
        scope = ("Luna checks ordinary speech for spelling, too." if self.repairs else
                 "Luna looks for requests and replies to edits.")
        memory = ("It may include the last result from this window for 60 seconds. Tabs share a window."
                  if self.context else "It uses only this recording.")
        effect = ("Edits go to the next filter or delivery." if self.mode == "apply" else
                  "Preview passes the original words, including requests, to later steps.")
        return f"Transcript text goes to OpenAI using your API key. Usage may be billed. {scope} {memory} {effect}"


@dataclass(frozen=True)
class Transform:
    type: str
    text: str = ''
    find: str = ''
    replace: str = ''
    suffix = ''

    @property
    def name(self):
        return self.type

    def apply(self, value):
        if self.type == 'trim':
            return value.strip()
        if self.type == 'spaces':
            return ' '.join(value.split())
        if self.type == 'upper':
            return value.upper()
        if self.type == 'lower':
            return value.lower()
        if self.type == 'prefix':
            return self.text + value
        if self.type == 'suffix':
            return value + self.text
        if self.type == 'replace':
            return value.replace(self.find, self.replace)
        raise ValueError(f'Unknown transform: {self.type}')


@dataclass(frozen=True)
class Program:
    """A Python post-processor pinned with every file it links to. It runs in a worker, not as a script."""
    file: Path
    root: Path
    revision: str
    providers: tuple
    graph: bool
    suffix = ''

    @property
    def name(self):
        return self.file.name


def preset_stages(target: Path, *, root=None) -> tuple[Path | Transform | Luna | Program, ...]:
    from . import chain

    if entry := post_entry(target):
        from ...post.files import program
        if chain.has_manifest(target):
            raise ValueError("A Python post-processor cannot also have a step manifest.")
        return (program(root or target.parent, entry),)
    if chain.has_manifest(target):
        return chain.resolve(target)
    if target.is_symlink() and chain.has_manifest(target.resolve()):
        raise ValueError('Cannot chain a symlinked preset')
    return legacy_stages(target)
