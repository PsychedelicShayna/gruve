"""Opt-in Vim action stage. Models select labels, never keys, Ex, or Lua."""
import json
import re
import sys
import time
from dataclasses import dataclass
from pathlib import Path

from . import target as vim_target
from .. import decisions, inference


_COUNTED = {
    'move_up': 'k', 'move_down': 'j', 'move_left': 'h', 'move_right': 'l',
    'next_word': 'w', 'previous_word': 'b', 'delete_words': 'dw',
    'delete_lines': 'dd', 'delete_characters': 'x', 'yank_lines': 'yy',
    'undo': 'u', 'redo': '\x12', 'rot13_lines': 'g??', 'goto_line': 'G',
}
_FIXED = {
    'go_top': 'gg', 'go_bottom': 'G', 'line_start': '0', 'line_end': '$',
    'delete_to_top': 'dgg', 'delete_to_bottom': 'dG', 'delete_to_line_end': 'D',
}
_OPERATIONS = [*_COUNTED, *_FIXED, 'rot13_above', 'generate_code', 'cancel']
_INSTRUCTIONS = '''Classify one spoken Vim command. Use the final corrected intent, ignoring
false starts. Cancel for never mind, wait/stop without a correction, unrelated dictation,
ambiguous or unsupported requests, or multiple independent commands. Go back means undo;
retry means redo. Distinguish delete through the beginning (dg top, d g g) from delete
through the end of the file (D shift G). A specific absolute line is goto_line. Ignore
numeric counts when choosing labels. ROT thirteen is a cipher, not a count: rot13_above
means lines strictly above the cursor; rot13_lines starts on the current line. Only use
generate_code for explicit requests to write or generate code, never to run it.'''
_CODE = '''Return only the requested literal source code for insertion below the cursor.
No markdown fences or commentary. Do not execute commands. No editor contents are available.'''


@dataclass(frozen=True)
class Action:
    operation: str
    count: int = 1


def _mappings(path):
    if not path.exists():
        return {}
    data = json.loads(path.read_text())
    if not isinstance(data, dict):
        raise ValueError('expected a mapping object')
    for description, target in data.items():
        if not description.strip():
            raise ValueError('empty mapping description')
        if isinstance(target, str) and target in _OPERATIONS:
            continue
        if (not isinstance(target, dict) or set(target) != {'keys'}
                or not isinstance(target['keys'], str)
                or not re.fullmatch(r'<leader>[A-Za-z0-9]+|<Plug>\([A-Za-z0-9_.-]+\)', target['keys'])):
            raise ValueError('invalid mapping target')
    return data


def classify(provider, text, mappings=None):
    """Pure classification boundary for comparing providers; no editor or code generation."""
    instructions = _INSTRUCTIONS
    options = _OPERATIONS.copy()
    for index, (description, target) in enumerate((mappings or {}).items()):
        if isinstance(target, dict):
            target = f'mapping_{index}'
            options.append(target)
        instructions += f'\n{json.dumps(description)} means {target}.'
    label = decisions.decide(provider, instructions, text, options)
    if label not in options:
        raise ValueError('unknown Vim operation')
    return label


_SMALL = 'zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen'.split()
_TENS = 'twenty thirty forty fifty sixty seventy eighty ninety'.split()
_NUMBERS = {**{word: i for i, word in enumerate(_SMALL)},
            **{word: i * 10 for i, word in enumerate(_TENS, 2)}}


def _count(text, absolute):
    text = re.sub(r'\brot[ -]?(?:13|thirteen)\b', '', text.lower())
    *dropped, text = re.split(r'\b(?:actually|i mean|make that|no|rather)\b', text)
    if re.search(r'\b(?:negative|minus|zero)\b|(?<!\w)-\d|\d[.]\d', text):
        raise ValueError('invalid count')
    tokens = re.findall(r'\d+|[a-z]+', text)
    total = group = 0
    previous = None
    for token in tokens:
        if token == 'and' and previous == 'hundred':
            continue
        if token == 'hundred' and previous == 'unit':
            group *= 100
            previous = 'hundred'
        elif token == 'thousand' and group and not total:
            total, group, previous = group * 1000, 0, 'thousand'
        elif token.isdecimal() or token in _NUMBERS:
            n = int(token) if token.isdecimal() else _NUMBERS[token]
            if previous not in (None, 'hundred', 'thousand') and not (previous == 'tens' and n < 10):
                raise ValueError('ambiguous count')
            group += n
            previous = 'unit' if n < 10 else 'tens' if token in _TENS else 'number'
        elif token in ('hundred', 'thousand', 'million', 'billion'):
            raise ValueError('unsupported count')
        elif previous:
            previous = 'end'
    if not previous and any(t.isdecimal() or t in _NUMBERS for t in re.findall(r'\d+|[a-z]+', ' '.join(dropped))):
        raise ValueError('correction leaves the count unclear')
    n = total + group if previous else (0 if absolute else 1)
    if not 1 <= n <= (1_000_000 if absolute else 999):
        raise ValueError('missing or out-of-range count')
    return n


def plan(provider, text, mappings=None):
    if not text.strip() or re.search(r'\b(?:never\s*mind|scratch that|cancel(?: that| it)?)\W*$', text, re.I):
        return Action('cancel')
    label = classify(provider, text, mappings)
    if label in _COUNTED or label == 'rot13_above':
        return Action(label, _count(text, label == 'goto_line'))
    return Action(label)


# Both RPCs check the attached TUI and normal buffer. The second checks the exact
# editing context again atomically with the edit, after potentially slow inference.
_EDITOR = '''
local tui, deadline, expected, kind, value, count = ...
local a = vim.api
local uis = a.nvim_list_uis()
assert(#uis == 1 and os.time() <= deadline)
local client = a.nvim_get_chan_info(uis[1].chan).client
assert(client.name == 'nvim-tui' and tonumber(client.attributes.pid) == tui)
assert(vim.fn.mode(1) == 'n' and not a.nvim_get_mode().blocking and vim.bo.buftype == '')
local cursor = a.nvim_win_get_cursor(0)
local state = {a.nvim_get_current_win(), a.nvim_get_current_buf(), a.nvim_buf_get_changedtick(0), cursor}
if expected == nil then return state end
assert(vim.deep_equal(state, expected))
if kind == 'code' then
  local row = cursor[1]
  local start = a.nvim_get_current_line() == '' and row - 1 or row
  a.nvim_buf_set_lines(0, start, row, true, value)
else
  local mapped = kind == 'mapping'
  if mapped then
    local mapping = vim.fn.maparg(value, 'n', false, true)
    assert(mapping.lhsraw and not mapping.lhsraw:find('[\\r\\n]'))
    value = mapping.lhsraw
  elseif kind == 'rot13_above' then
    assert(cursor[1] > count)
    a.nvim_win_set_cursor(0, {cursor[1] - count, 0})
  elseif kind == 'goto_line' then
    assert(count <= a.nvim_buf_line_count(0))
  end
  a.nvim_cmd({cmd='normal', bang=not mapped, args={value}, magic={bar=false, file=false}}, {})
end
return true
'''


def _payload(action, mappings, text):
    op, n = action.operation, action.count
    if op == 'generate_code':
        code = inference.code(_CODE, text)
        if not code.strip() or '\0' in code:
            raise ValueError('invalid generated text')
        return 'code', code.splitlines()
    if op == 'rot13_above':
        return op, f'{n}g??'
    if op in _COUNTED:
        return op, f'{n}{_COUNTED[op]}'
    if op in _FIXED:
        return op, _FIXED[op]
    for i, target in enumerate(mappings.values()):
        if op == f'mapping_{i}' and isinstance(target, dict):
            return 'mapping', target['keys']
    raise ValueError('invalid action')


def execute(provider, text, mappings):
    focus = vim_target.focused()
    tui = focus[1]
    with vim_target.connect(tui) as sock:
        state = vim_target.rpc(sock, _EDITOR, tui, int(time.time()) + 2)
        if not isinstance(state, list) or len(state) != 4:
            raise RuntimeError('invalid editor snapshot')
        action = plan(provider, text, mappings)
        if action.operation == 'cancel':
            return
        kind, value = _payload(action, mappings, text)
        if vim_target.focused() != focus:
            raise RuntimeError('editor focus changed')
        if vim_target.rpc(sock, _EDITOR, tui, int(time.time()) + 2, state, kind, value, action.count) is not True:
            raise RuntimeError('editor command failed')


def main(provider):
    try:
        mappings = _mappings(Path(sys.argv[0]).resolve().with_name('mappings.json'))
        execute(provider, sys.stdin.read().strip(), mappings)
    except Exception:
        print('Vim action failed; check focused Neovim, mappings and provider configuration', file=sys.stderr)
        return 1
    return 0
