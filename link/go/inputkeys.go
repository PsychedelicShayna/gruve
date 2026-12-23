package main

import (
	"context"
	"encoding/binary"
	"fmt"
	"os"
	"os/exec"
	"strconv"
	"strings"
	"time"
)

// Append-only VPCT key IDs. Android's KeyCatalog.kt uses the same order.
var portalKeys = []string{
	"",
	"a",                     // 1
	"b",                     // 2
	"c",                     // 3
	"d",                     // 4
	"e",                     // 5
	"f",                     // 6
	"g",                     // 7
	"h",                     // 8
	"i",                     // 9
	"j",                     // 10
	"k",                     // 11
	"l",                     // 12
	"m",                     // 13
	"n",                     // 14
	"o",                     // 15
	"p",                     // 16
	"q",                     // 17
	"r",                     // 18
	"s",                     // 19
	"t",                     // 20
	"u",                     // 21
	"v",                     // 22
	"w",                     // 23
	"x",                     // 24
	"y",                     // 25
	"z",                     // 26
	"0",                     // 27
	"1",                     // 28
	"2",                     // 29
	"3",                     // 30
	"4",                     // 31
	"5",                     // 32
	"6",                     // 33
	"7",                     // 34
	"8",                     // 35
	"9",                     // 36
	"F1",                    // 37
	"F2",                    // 38
	"F3",                    // 39
	"F4",                    // 40
	"F5",                    // 41
	"F6",                    // 42
	"F7",                    // 43
	"F8",                    // 44
	"F9",                    // 45
	"F10",                   // 46
	"F11",                   // 47
	"F12",                   // 48
	"Home",                  // 49
	"End",                   // 50
	"Left",                  // 51
	"Right",                 // 52
	"Up",                    // 53
	"Down",                  // 54
	"Prior",                 // 55
	"Next",                  // 56
	"Insert",                // 57
	"Delete",                // 58
	"BackSpace",             // 59
	"space",                 // 60
	"Tab",                   // 61
	"Return",                // 62
	"Escape",                // 63
	"Menu",                  // 64
	"semicolon",             // 65
	"colon",                 // 66
	"minus",                 // 67
	"period",                // 68
	"slash",                 // 69
	"bar",                   // 70
	"bracketleft",           // 71
	"bracketright",          // 72
	"braceleft",             // 73
	"braceright",            // 74
	"parenleft",             // 75
	"parenright",            // 76
	"backslash",             // 77
	"apostrophe",            // 78
	"quotedbl",              // 79
	"grave",                 // 80
	"asciitilde",            // 81
	"underscore",            // 82
	"equal",                 // 83
	"plus",                  // 84
	"comma",                 // 85
	"less",                  // 86
	"greater",               // 87
	"question",              // 88
	"exclam",                // 89
	"at",                    // 90
	"numbersign",            // 91
	"dollar",                // 92
	"percent",               // 93
	"asciicircum",           // 94
	"ampersand",             // 95
	"asterisk",              // 96
	"F13",                   // 97
	"F14",                   // 98
	"F15",                   // 99
	"F16",                   // 100
	"F17",                   // 101
	"F18",                   // 102
	"F19",                   // 103
	"F20",                   // 104
	"F21",                   // 105
	"F22",                   // 106
	"F23",                   // 107
	"F24",                   // 108
	"Control_L",             // 109
	"Control_R",             // 110
	"Alt_L",                 // 111
	"Alt_R",                 // 112
	"Shift_L",               // 113
	"Shift_R",               // 114
	"Super_L",               // 115
	"Super_R",               // 116
	"ISO_Level3_Shift",      // 117
	"Multi_key",             // 118
	"Caps_Lock",             // 119
	"Num_Lock",              // 120
	"Scroll_Lock",           // 121
	"Print",                 // 122
	"Sys_Req",               // 123
	"Pause",                 // 124
	"Break",                 // 125
	"KP_0",                  // 126
	"KP_1",                  // 127
	"KP_2",                  // 128
	"KP_3",                  // 129
	"KP_4",                  // 130
	"KP_5",                  // 131
	"KP_6",                  // 132
	"KP_7",                  // 133
	"KP_8",                  // 134
	"KP_9",                  // 135
	"KP_Add",                // 136
	"KP_Subtract",           // 137
	"KP_Multiply",           // 138
	"KP_Divide",             // 139
	"KP_Decimal",            // 140
	"KP_Enter",              // 141
	"KP_Equal",              // 142
	"KP_Separator",          // 143
	"KP_Home",               // 144
	"KP_End",                // 145
	"KP_Left",               // 146
	"KP_Right",              // 147
	"KP_Up",                 // 148
	"KP_Down",               // 149
	"KP_Prior",              // 150
	"KP_Next",               // 151
	"KP_Insert",             // 152
	"KP_Delete",             // 153
	"KP_Begin",              // 154
	"XF86AudioMute",         // 155
	"XF86AudioLowerVolume",  // 156
	"XF86AudioRaiseVolume",  // 157
	"XF86AudioPlay",         // 158
	"XF86AudioPause",        // 159
	"XF86AudioStop",         // 160
	"XF86AudioPrev",         // 161
	"XF86AudioNext",         // 162
	"XF86AudioRecord",       // 163
	"XF86AudioRewind",       // 164
	"XF86AudioForward",      // 165
	"XF86AudioMicMute",      // 166
	"XF86Eject",             // 167
	"XF86MonBrightnessDown", // 168
	"XF86MonBrightnessUp",   // 169
	"XF86PowerOff",          // 170
	"XF86Sleep",             // 171
	"XF86WakeUp",            // 172
	"XF86Back",              // 173
	"XF86Forward",           // 174
	"XF86Stop",              // 175
	"XF86Refresh",           // 176
	"XF86Search",            // 177
	"XF86Favorites",         // 178
	"XF86HomePage",          // 179
	"XF86WWW",               // 180
	"XF86Mail",              // 181
	"XF86Calculator",        // 182
	"XF86MyComputer",        // 183
	"XF86AudioMedia",        // 184
}

const (
	inputKeyTap byte = iota
	inputKeyPress
	inputKeyRelease
)

type inputKey struct {
	id     int
	mods   byte
	action byte
}

func decodeInputKey(q portalRequest) (inputKey, error) {
	key := inputKey{int(binary.BigEndian.Uint16(q.data[:2])), q.data[2], q.data[3]}
	if key.id < 1 || key.id >= len(portalKeys) || key.mods&^byte(15) != 0 || key.action > inputKeyRelease {
		return inputKey{}, fmt.Errorf("invalid key action")
	}
	return key, nil
}

var inputCodeNames = func() [256]string {
	var names [256]string
	for code := 1; code < len(names); code++ {
		names[code] = strconv.Itoa(code)
	}
	return names
}()

type inputKeyMapping struct {
	code     byte
	mods     byte
	fallback byte // xdotool's temporary code, only for an entirely unmapped tap
}

type inputKeyHold struct {
	codes [5]byte
	n     int
}

type inputKeyboard struct {
	mapping      []inputKeyMapping
	modifiers    [4][2]byte
	modifierKeys [256]bool
	holds        []inputKeyHold
	refs         [256]uint16
	owned        [256]bool // includes downs whose completion is still uncertain
}

// Symbolic xdotool keyup also releases implied modifiers (and Control_R even
// presses Control_L). Resolve once, then send raw codes without those aliases.
func loadInputKeyboard(sess session) (*inputKeyboard, error) {
	tool, ok := lookTool("xmodmap")
	if !ok {
		return nil, fmt.Errorf("xmodmap missing")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, tool, "-pke")
	cmd.Env = append(overlayEnv(os.Environ(), sess.env), "LC_ALL=C")
	mapping, err := cmd.Output()
	if err != nil {
		return nil, fmt.Errorf("X11 keymap unavailable")
	}
	return parseInputKeyboard(string(mapping))
}

func parseInputKeyboard(text string) (*inputKeyboard, error) {
	resolved := make(map[string]inputKeyMapping)
	present := make(map[string]bool)
	var scratch byte
	for _, line := range strings.Split(text, "\n") {
		fields := strings.Fields(line)
		if len(fields) < 3 || fields[0] != "keycode" || fields[2] != "=" {
			continue
		}
		code, err := strconv.Atoi(fields[1])
		if err != nil || code < 8 || code > 255 {
			return nil, fmt.Errorf("invalid X11 keymap")
		}
		empty := true
		for column, name := range fields[3:] {
			if name == "NoSymbol" {
				continue
			}
			empty = false
			present[name] = true
			if column > 1 {
				continue // other layout groups may not be held as raw primary-group keys
			}
			mods := byte(0)
			if column == 1 {
				switch {
				case name == "Sys_Req":
					mods = 2 // PC_ALT_LEVEL2: Alt+Print
				case name == "Break":
					mods = 1 // PC_CONTROL_LEVEL2: Ctrl+Pause
				case strings.HasPrefix(name, "KP_"):
					// KEYPAD level 2 follows Num Lock, as on the physical keypad.
				default:
					mods = 4
				}
			}
			old, found := resolved[name]
			if !found || mods < old.mods || (mods == old.mods && byte(code) < old.code) {
				resolved[name] = inputKeyMapping{code: byte(code), mods: mods}
			}
		}
		if empty && (scratch == 0 || byte(code) < scratch) {
			scratch = byte(code)
		}
	}
	keyboard := &inputKeyboard{
		mapping: make([]inputKeyMapping, len(portalKeys)),
		holds:   make([]inputKeyHold, len(portalKeys)),
	}
	for id, name := range portalKeys[1:] {
		mapping := resolved[name]
		if mapping.code == 0 && !present[name] {
			// libxdo borrows the first empty code for an unmapped symbolic tap.
			// Do not reserve or proactively remap any live keyboard key.
			mapping.fallback = scratch
		}
		keyboard.mapping[id+1] = mapping
	}
	for bit, names := range [4][2]string{{"Control_L", "Control_R"}, {"Alt_L", "Alt_R"}, {"Shift_L", "Shift_R"}, {"Super_L", "Super_R"}} {
		for side, name := range names {
			keyboard.modifiers[bit][side] = resolved[name].code
		}
		if keyboard.modifiers[bit][0] == 0 {
			keyboard.modifiers[bit][0] = keyboard.modifiers[bit][1]
		}
		if keyboard.modifiers[bit][0] == 0 {
			return nil, fmt.Errorf("X11 keymap has no %s key", names[0])
		}
	}
	for _, name := range []string{"Control_L", "Control_R", "Alt_L", "Alt_R", "Shift_L", "Shift_R", "Super_L", "Super_R", "Meta_L", "Meta_R", "Hyper_L", "Hyper_R", "ISO_Level3_Shift", "ISO_Level5_Shift", "Mode_switch", "Caps_Lock", "Num_Lock", "Scroll_Lock"} {
		if code := resolved[name].code; code != 0 {
			keyboard.modifierKeys[code] = true
		}
	}
	return keyboard, nil
}

type inputKeyPlan struct {
	args         []string
	released     [5]byte
	releaseCount int
}

func (p *inputKeyPlan) up(code byte) {
	p.args = append(p.args, "keyup", "--delay", "0", inputCodeNames[code])
	p.released[p.releaseCount] = code
	p.releaseCount++
}

func (k *inputKeyboard) modifierCode(bit int) byte {
	left, right := k.modifiers[bit][0], k.modifiers[bit][1]
	if k.refs[left] != 0 || right == 0 || k.refs[right] == 0 {
		return left
	}
	return right
}

func (k *inputKeyboard) components(code, mods byte) inputKeyHold {
	var hold inputKeyHold
	add := func(code byte) {
		for _, old := range hold.codes[:hold.n] {
			if old == code {
				return
			}
		}
		hold.codes[hold.n] = code
		hold.n++
	}
	for bit := 0; bit < 4; bit++ {
		if mods&(1<<bit) != 0 {
			add(k.modifierCode(bit))
		}
	}
	add(code)
	return hold
}

func (k *inputKeyboard) plan(key inputKey) (inputKeyPlan, error) {
	var plan inputKeyPlan
	hold := k.holds[key.id]
	if key.action == inputKeyRelease {
		// A release belongs to its original press, not the caller's current
		// modifier row. Releasing an absent owner must not release another hold.
		if hold.n == 0 {
			return plan, nil
		}
		plan.args = make([]string, 0, hold.n*4+2)
		for n := hold.n - 1; n >= 0; n-- {
			code := hold.codes[n]
			k.refs[code]--
			if k.refs[code] == 0 {
				plan.up(code)
			}
		}
		k.holds[key.id] = inputKeyHold{}
		return plan, nil
	}
	if key.action == inputKeyPress && hold.n != 0 {
		return plan, nil
	}
	mapping := k.mapping[key.id]
	if mapping.code == 0 {
		if key.action != inputKeyTap || mapping.fallback == 0 {
			return plan, fmt.Errorf("key is unavailable for this X11 keymap action")
		}
		for _, owned := range k.owned {
			if owned {
				return plan, fmt.Errorf("unmapped key cannot be tapped while keys are held")
			}
		}
		// A symbolic tap is only safe with no held ownership. Record its known
		// scratch code before dispatch so even child-death teardown can release it.
		hold = k.components(mapping.fallback, key.mods)
		plan.args = make([]string, 0, hold.n*8+6)
		for _, code := range hold.codes[:hold.n-1] {
			k.owned[code] = true
			plan.args = append(plan.args, "keydown", "--delay", "0", inputCodeNames[code])
		}
		k.owned[mapping.fallback] = true
		// Give consumers time to resolve libxdo's temporary keysym mapping.
		plan.args = append(plan.args, "key", "--delay", "20", portalKeys[key.id])
		plan.up(mapping.fallback)
		for n := hold.n - 2; n >= 0; n-- {
			plan.up(hold.codes[n])
		}
		return plan, nil
	}
	hold = k.components(mapping.code, key.mods|mapping.mods)
	plan.args = make([]string, 0, hold.n*8+2)
	for _, code := range hold.codes[:hold.n] {
		if k.refs[code] == 0 {
			k.owned[code] = true
			plan.args = append(plan.args, "keydown", "--delay", "0", inputCodeNames[code])
		}
		if key.action == inputKeyPress {
			k.refs[code]++
		}
	}
	if key.action == inputKeyPress {
		k.holds[key.id] = hold
		return plan, nil
	}
	if k.refs[mapping.code] != 0 {
		// Repeating an already-held physical key must never introduce a keyup.
		plan.args = append(plan.args, "keydown", "--delay", "0", inputCodeNames[mapping.code])
	}
	for n := hold.n - 1; n >= 0; n-- {
		code := hold.codes[n]
		if k.refs[code] == 0 {
			plan.up(code)
		}
	}
	return plan, nil
}

func (k *inputKeyboard) settle(plan inputKeyPlan) {
	for _, code := range plan.released[:plan.releaseCount] {
		k.owned[code] = false
	}
}

func (k *inputKeyboard) releaseArgs(args []string) []string {
	// Other keys go up first, so teardown cannot fire an unmodified key action.
	for _, modifier := range []bool{false, true} {
		for code, owned := range k.owned {
			if owned && k.modifierKeys[code] == modifier {
				args = append(args, "keyup", "--delay", "0", inputCodeNames[code])
			}
		}
	}
	return args
}

func (k *inputKeyboard) allowsText() bool {
	for code, owned := range k.owned {
		if owned && !k.modifierKeys[code] {
			return false
		}
	}
	return true
}

func (i *inputInjector) key(key inputKey) error {
	plan, err := i.keyboard.plan(key)
	if err != nil || len(plan.args) == 0 {
		return err
	}
	plan.args = append(plan.args, "getmouselocation", "--shell")
	if err := i.run(plan.args); err != nil {
		return err
	}
	if err := i.awaitBarrier(2 * time.Second); err != nil {
		return err
	}
	i.keyboard.settle(plan)
	return nil
}

func (i *inputInjector) cleanup(buttons *[4]bool) error {
	var args []string
	for button := 1; button <= 3; button++ {
		if buttons[button] {
			args = append(args, "mouseup", inputCodeNames[button])
		}
	}
	if i.keyboard != nil {
		args = i.keyboard.releaseArgs(args)
	}
	if len(args) == 0 {
		return nil
	}
	if i.cmd != nil {
		// A successful barrier proves all prior operations and the releases
		// completed. Never start another injector while this one can still act.
		if err := i.run(append(args, "getmouselocation", "--shell")); err == nil {
			if err := i.awaitBarrier(2 * time.Second); err == nil {
				return nil
			}
		}
	}
	i.close()
	// The session has ended and its sole persistent injector is now reaped.
	// XTEST does not release keys on client death: exceptional teardown sends
	// ONLY recorded release operations, never a prior press, text or movement.
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, i.tool, args...)
	cmd.Env = append(overlayEnv(os.Environ(), i.sess.env), "LC_ALL=C.UTF-8")
	cmd.Stderr = lineLogger("input cleanup: ")
	if err := cmd.Run(); err != nil {
		return fmt.Errorf("input release-only cleanup failed: %w", err)
	}
	logf("input: ended session required release-only cleanup")
	return nil
}
