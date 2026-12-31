"""Name a pressed key the way Neovim does, or leave it to the window."""
from PySide6.QtCore import Qt

NAMED = {
    Qt.Key_Escape: 'Esc', Qt.Key_Return: 'CR', Qt.Key_Enter: 'CR', Qt.Key_Backspace: 'BS', Qt.Key_Delete: 'Del',
    Qt.Key_Tab: 'Tab', Qt.Key_Backtab: 'S-Tab', Qt.Key_Home: 'Home', Qt.Key_End: 'End', Qt.Key_Left: 'Left',
    Qt.Key_Right: 'Right', Qt.Key_Up: 'Up', Qt.Key_Down: 'Down',
    Qt.Key_PageUp: 'PageUp', Qt.Key_PageDown: 'PageDown',
}
MOVING = {Qt.Key_Home, Qt.Key_End, Qt.Key_Left, Qt.Key_Right, Qt.Key_Up, Qt.Key_Down}
# In Normal mode an accent key is the character itself, not the start of an accented letter.
ACCENTS = {
    Qt.Key_Dead_Grave: '`', Qt.Key_Dead_Acute: "'", Qt.Key_Dead_Circumflex: '^', Qt.Key_Dead_Tilde: '~',
    Qt.Key_Dead_Diaeresis: '"',
}
# Ctrl with these belongs to the window: save, complete, run, change tab and size.
KEPT = {
    Qt.Key_S, Qt.Key_Space, Qt.Key_Return, Qt.Key_Enter, Qt.Key_Tab, Qt.Key_Backtab,
    Qt.Key_Equal, Qt.Key_Plus, Qt.Key_Minus, Qt.Key_0,
}
CONTROL = {
    Qt.Key_BracketLeft: '[', Qt.Key_BracketRight: ']', Qt.Key_Backslash: '\\', Qt.Key_6: '^',
    Qt.Key_AsciiCircum: '^', Qt.Key_Underscore: '_', Qt.Key_At: '@',
}


def spell(text):
    """Typed text, with nothing in it that Neovim would read as the name of a key."""
    return text.replace('<', '<lt>')


def name_key(event):
    """What to type into Neovim for a key press, or '' for a key that is the window's."""
    key, held = event.key(), event.modifiers()
    control, shift = bool(held & Qt.ControlModifier), bool(held & Qt.ShiftModifier)
    if held & (Qt.AltModifier | Qt.MetaModifier) or control and key in KEPT:
        return ''
    if key in NAMED:
        return f'<{"C-" if control else "S-" if shift and key in MOVING else ""}{NAMED[key]}>'
    if key == Qt.Key_Insert:  # With Ctrl or Shift it copies or pastes.
        return '' if control or shift else '<Insert>'
    if control:
        if shift and Qt.Key_A <= key <= Qt.Key_Z:
            return ''
        if Qt.Key_A <= key <= Qt.Key_Z:
            return f'<C-{chr(key).lower()}>'
        return f'<C-{CONTROL[key]}>' if key in CONTROL else ''
    text = ACCENTS.get(key) or event.text()
    return spell(text) if text and text.isprintable() else ''
