"""The filters on disk and which of them is active.

<root>/presets/<name>  a filter, see stages.py. A folder inside another one is
                       a filter too when it holds main.graph.py; its name is
                       its path below presets.
<root>/active-preset   symlink to a filter folder or to one executable.
                       Absent: the raw transcript is used.
"""
import json
import os
import shutil
from pathlib import Path

from .stages import DRAWING, ENTRY, Luna, check_alias, preset_stages
from ...core import files
from ...core.files import executable

EXAMPLES = Path(__file__).resolve().parent / 'examples'


class Presets:
    def __init__(self, root):
        self.root = Path(root)
        self.presets = self.root / 'presets'
        self.active_preset = self.root / 'active-preset'

    def ensure_presets(self):
        self.root.mkdir(parents=True, exist_ok=True)
        if not self.presets.exists():
            # Examples are seeded once; deleting them later is respected.
            shutil.copytree(EXAMPLES / 'presets', self.presets)

    def preset_names(self):
        if not self.presets.is_dir():
            return []
        return sorted(p.name for p in self.presets.iterdir() if not p.name.startswith('.') and (p.is_dir() or executable(p)))

    def processor_names(self):
        """Keep support files in Studio, out of the dictation and History pickers.

        An existing selection stays visible even if its last step was removed.
        """
        from . import chain
        active = self.preset()
        def can_select(name):
            path = self.presets / name
            try:
                if name == active or not path.is_dir() or chain.has_manifest(path) or (path / DRAWING).is_file():
                    return True
                return any(not child.name.startswith('.') and executable(child) for child in path.iterdir())
            except OSError:
                # Keep the normal explanation for a folder that cannot be read.
                return True
        names = [name for name in self.preset_names() if can_select(name)]
        names.extend(self.nested_processors())
        return sorted(names, key=str.casefold)

    def nested_processors(self):
        """A folder below the top level is a choice only when it holds an executable graph.

        A graph kept inside another post-processor is one of its parts. It is not
        a choice of its own unless someone has already selected it.
        """
        names = []
        for base, dirs, filenames in os.walk(self.presets, followlinks=False):
            dirs[:] = [d for d in dirs if not d.startswith(".") and d != "__pycache__"]
            folder = Path(base)
            if folder == self.presets or ENTRY not in filenames:
                continue
            dirs.clear()
            path = folder / ENTRY
            if folder.parent != self.presets and not path.is_symlink() and executable(path):
                names.append(str(folder.relative_to(self.presets)))
        active = self.preset()
        if active and "/" in active and not os.path.isabs(active) and active not in names:
            names.append(active)
        return names

    def preset(self):
        """Display name of the active preset, or None for raw."""
        if not os.path.lexists(self.active_preset):
            return None
        target = Path(os.path.realpath(self.active_preset))
        presets = self.presets.resolve()
        if target.is_relative_to(presets) and target != presets and (target / ENTRY).is_file():
            return str(target.relative_to(presets))
        return target.name if target.parent == presets or not self.active_preset.is_symlink() else str(target)

    def stages(self):
        if not os.path.lexists(self.active_preset):
            return ()
        target = self.active_preset.resolve()
        if self.active_preset.is_symlink():
            direct = Path(os.path.abspath(self.active_preset.parent / self.active_preset.readlink()))
            if direct.is_symlink() or direct.parent.is_symlink():
                # Do not silently bypass a single-file sidecar through an alias.
                from . import chain
                if chain.has_manifest(direct) or chain.has_manifest(target):
                    raise ValueError('Cannot chain a symlinked preset')
                check_alias(direct, target)
        return preset_stages(target, root=self.presets)

    def _selection(self, name):
        if "/" in name:
            from .library import processor_path
            return processor_path(self, name)
        return self.presets / name

    def activate_preset(self, name, confirm):
        """Ask outside the editor lock, then select only the reviewed steps."""
        from . import chain
        if name in (None, '', 'none'):
            with chain.lock(self, follow_root=True):
                return self.select_preset(name)
        path = self._selection(name)
        stages = preset_stages(path, root=self.presets)
        if stages and isinstance(stages[0], Luna) and not confirm(stages[0]):
            return
        with chain.lock(self):
            if preset_stages(path, root=self.presets) != stages:
                raise ValueError('This pipeline changed. Review it before selecting it again.')
            self.select_preset(name)

    def select_preset(self, name, *, separate_preview=False):
        if name in (None, '', 'none'):
            self.active_preset.unlink(missing_ok=True)
            return
        path = self._selection(name)
        stages = preset_stages(path, root=self.presets)
        files.point(self.active_preset, path)
        if stages and isinstance(stages[0], Luna):
            self.approve_luna(name, stages[0], separate_preview=separate_preview)

    def _luna_choice(self, name, stage, *, separate_preview=False):
        # Old persistent bars can replace this link themselves, including
        # with the same destination. Bind approval to this selection only.
        selected = self.active_preset.lstat()
        if not self.active_preset.is_symlink() or self.preset() != name:
            raise ValueError('Pipeline changed. Select it again in the Pipeline menu.')
        record = [selected.st_ino, selected.st_ctime_ns, name, stage.mode, stage.repairs, stage.context]
        if separate_preview:
            if stage.mode != 'preview':
                raise ValueError('A separate preview requires Luna Preview')
            record.append('separate-preview')
        return json.dumps(record)

    def approve_luna(self, name, stage, *, separate_preview=False):
        payload = self._luna_choice(name, stage, separate_preview=separate_preview)
        files.save(self.root / '.luna-choice', payload)

    def check_luna(self, name, stage):
        try:
            choice = (self.root / '.luna-choice').read_text(encoding='utf-8')
            if choice == self._luna_choice(name, stage):
                return False
            if stage.mode == 'preview' and choice == self._luna_choice(name, stage, separate_preview=True):
                return True
        except (OSError, UnicodeError):
            pass
        raise ValueError('Choose this pipeline in the Pipeline menu to approve Luna and OpenAI before recording.')
