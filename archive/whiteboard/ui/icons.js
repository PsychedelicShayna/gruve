// 24x24 stroke icons: inner markup only, drawn with currentColor by the radial menu.
export const icons={
  select:'<path d="M5 3l13 7-6 2 3.5 7-2.6 1.3-3.5-7L5 18z"/>',
  laser:'<circle cx="12" cy="12" r="3"/><path d="M12 3v3M12 18v3M3 12h3M18 12h3M5.6 5.6l2.1 2.1M16.3 16.3l2.1 2.1M18.4 5.6l-2.1 2.1M7.7 16.3l-2.1 2.1"/>',
  mark:'<path d="M12 21s-6.5-6-6.5-11a6.5 6.5 0 0 1 13 0c0 5-6.5 11-6.5 11z"/><circle cx="12" cy="10" r="2.2"/>',
  card:'<rect x="3.5" y="5" width="17" height="14" rx="3"/><path d="M7 10h10M7 14h6"/>',
  text:'<path d="M5 6.5h14M12 6.5V19M9 19h6"/>',
  rect:'<rect x="4" y="6" width="16" height="12" rx="1.5"/>',
  ellipse:'<ellipse cx="12" cy="12" rx="8.5" ry="6"/>',
  connector:'<circle cx="5.5" cy="17.5" r="2"/><circle cx="18.5" cy="6.5" r="2"/><path d="M7.2 16.2c4-1 3-8 9.3-8.6M14.5 5.5l2.2 1-1 2.3"/>',
  set:'<rect x="3.5" y="5" width="17" height="14" rx="3" stroke-dasharray="3 2.4"/><path d="M7 9.5h5"/><rect x="8" y="12" width="3.5" height="3.5" rx=".8"/><rect x="13" y="12" width="3.5" height="3.5" rx=".8"/>',
  code:'<path d="M8.5 7L3.5 12l5 5M15.5 7l5 5-5 5M13.5 5.5l-3 13"/>',
  table:'<rect x="3.5" y="5" width="17" height="14" rx="1.5"/><path d="M3.5 10h17M3.5 14.5h17M10 5v14"/>',
  list:'<path d="M9 7h11M9 12h11M9 17h11"/><circle cx="4.7" cy="7" r=".9"/><circle cx="4.7" cy="12" r=".9"/><circle cx="4.7" cy="17" r=".9"/>',
  label:'<path d="M6 19l6-14 6 14M8.4 14h7.2"/>',
};
export const icon=name=>`<svg viewBox="0 0 24 24" aria-hidden="true">${icons[name]||''}</svg>`;
