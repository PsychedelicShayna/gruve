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


def legacy_stages(target: Path) -> tuple[Path, ...]:
    """Resolve a preset, rejecting misplaced or disabled terminal actions."""
    if target.is_dir():
        files = sorted(p for p in target.iterdir() if not p.name.startswith('.'))
        stages = tuple(p for p in files if executable(p))
        if any(p.name.endswith(".post.py") for p in stages):
            raise ValueError("Select the graph directly instead of running its directory.")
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


def preset_stages(target: Path) -> tuple[Path | Transform | Luna, ...]:
    from . import chain

    if target.name.endswith(".post.py") and target.is_file():
        from ...post.files import program
        if chain.has_manifest(target):
            raise ValueError("A Python post-processor cannot also have a step manifest.")
        return (program(target.parent, target),)
    if chain.has_manifest(target):
        return chain.resolve(target)
    if target.is_symlink() and chain.has_manifest(target.resolve()):
        raise ValueError('Cannot chain a symlinked preset')
    return legacy_stages(target)
