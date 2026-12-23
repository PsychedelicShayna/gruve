// A floating panel: draggable by its header, collapsible, and it remembers where she put it.
const KEY='vwb-panels';
const saved=()=>{try{return JSON.parse(localStorage.getItem(KEY)||'{}');}catch{return {};}};
const store=(id,v)=>{try{localStorage.setItem(KEY,JSON.stringify({...saved(),[id]:v}));}catch{}};

// `place` gives the default position from the viewport size: ({w,h}, panelSize) => {x,y}.
export function createPanel({id,title,place,width,collapsedByDefault=false}){
  const el=document.createElement('section');el.className='panel';el.id=id;
  el.innerHTML='<header><h3></h3><button class="fold" title="Collapse or expand">–</button></header><div class="body"></div>';
  el.querySelector('h3').textContent=title;
  if(width)el.style.width=width+'px';
  document.body.append(el);
  const body=el.querySelector('.body'),head=el.querySelector('header'),fold=el.querySelector('.fold');
  const state={x:null,y:null,collapsed:collapsedByDefault,...(saved()[id]||{})};
  const clamp=()=>{
    const r=el.getBoundingClientRect();
    state.x=Math.max(4-r.width+60,Math.min(innerWidth-60,state.x));
    state.y=Math.max(4,Math.min(innerHeight-34,state.y));
  };
  const apply=()=>{
    if(state.x===null){const p=place({w:innerWidth,h:innerHeight},{w:el.offsetWidth,h:el.offsetHeight});state.x=p.x;state.y=p.y;state.fresh=true;}
    clamp();
    el.style.left=state.x+'px';el.style.top=state.y+'px';
    el.classList.toggle('collapsed',!!state.collapsed);fold.textContent=state.collapsed?'+':'–';
  };
  fold.onclick=()=>{state.collapsed=!state.collapsed;apply();store(id,state);};
  head.onpointerdown=e=>{
    if(e.target===fold||e.button!==0)return;
    const dx=e.clientX-state.x,dy=e.clientY-state.y;
    head.setPointerCapture(e.pointerId);el.classList.add('dragging');
    head.onpointermove=m=>{state.x=m.clientX-dx;state.y=m.clientY-dy;apply();};
    head.onpointerup=()=>{head.onpointermove=null;head.onpointerup=null;el.classList.remove('dragging');store(id,state);};
  };
  head.ondblclick=e=>{if(e.target!==fold)fold.click();};
  addEventListener('resize',apply);
  requestAnimationFrame(apply);
  return {el,body,state,apply};
}
