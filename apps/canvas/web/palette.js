// Colours by name, so that a scene looks right in every theme. Rust knows the names (schema.rs), only this file knows
// the colours. `name-ink` is the shade of a colour that is readable as text and thin lines.

const THEMES = {
  dark: {
    canvas: '#16131c', panel: '#231f2d', ink: '#f4efe6', soft: '#a79fb3', 'on-color': '#221a10',
    rose: '#ff8296', coral: '#ff9c70', amber: '#ffc861', leaf: '#93d989', teal: '#58d3c3', sky: '#79bcff', violet: '#b0a0ff', orchid: '#e796e8',
  },
  light: {
    canvas: '#f6f1e6', panel: '#fffdf8', ink: '#2a2332', soft: '#7d7387', 'on-color': '#221a10',
    rose: '#f7899b', coral: '#f79f74', amber: '#f8c65c', leaf: '#8fcf86', teal: '#5cc9bb', sky: '#7fb9f2', violet: '#ab9df5', orchid: '#dd92de',
    'rose-ink': '#b8304d', 'coral-ink': '#b4501b', 'amber-ink': '#8d6100', 'leaf-ink': '#2f7a35', 'teal-ink': '#0c756b', 'sky-ink': '#1f62ab', 'violet-ink': '#5a43bd', 'orchid-ink': '#94379a',
  },
};

let theme;
let known = new Map();

function hex(color) {
  const n = parseInt(color.slice(1), 16);
  return [n >> 16, (n >> 8) & 255, n & 255];
}

export function setTheme(name) {
  theme = THEMES[name];
  known = new Map();
  const root = document.documentElement;
  root.style.colorScheme = name;
  for (const key of ['canvas', 'panel', 'ink', 'soft', 'rose']) root.style.setProperty(`--${key}`, theme[key]);
}

/** `rose/40` → [r, g, b, alpha] */
export function color(paint) {
  let found = known.get(paint);
  if (!found) {
    const [name, percent] = paint.split('/');
    const plain = name.replace(/-ink$/, '');
    const value = theme[name] || theme[plain] || plain;
    found = [...hex(value.startsWith('#') ? value : theme.ink), percent === undefined ? 1 : percent / 100];
    known.set(paint, found);
  }
  return found;
}

export const css = ([r, g, b, a]) => `rgba(${r | 0},${g | 0},${b | 0},${a})`;
