// Minimap: the whole board at a glance. Drag the viewport rectangle to pan, click to jump, scroll to scale the
// rectangle about its own centre (zoom the board about the middle of the screen, not about the pointer).
import {createPanel} from './panel.js';

export function init(board){
  const panel=createPanel({id:'minimap',title:'Minimap',width:236,place:v=>({x:v.w-236-22,y:78})});
  const canvas=document.createElement('canvas');panel.body.append(canvas);
  const ctx=canvas.getContext('2d');
  let map=null,drag=null,pending=false;

  function layout(){
    const w=canvas.clientWidth||232,h=canvas.clientHeight||150,dpr=devicePixelRatio||1;
    if(canvas.width!==Math.round(w*dpr)||canvas.height!==Math.round(h*dpr)){canvas.width=Math.round(w*dpr);canvas.height=Math.round(h*dpr);}
    return {w,h,dpr};
  }
  function viewRect(){const s=board.viewSummary();return {x:s.cx-s.w/2,y:s.cy-s.h/2,w:s.w,h:s.h};}
  function compute(){
    const {w,h}=layout(),vr=viewRect(),sb=board.sceneBox();
    const x0=Math.min(vr.x,sb?sb.x:vr.x),y0=Math.min(vr.y,sb?sb.y:vr.y);
    const x1=Math.max(vr.x+vr.w,sb?sb.x+sb.w:vr.x+vr.w),y1=Math.max(vr.y+vr.h,sb?sb.y+sb.h:vr.y+vr.h);
    const pad=Math.max(x1-x0,y1-y0)*.04+10,ex={x:x0-pad,y:y0-pad,w:x1-x0+2*pad,h:y1-y0+2*pad};
    const k=Math.min(w/ex.w,h/ex.h);
    map={k,ox:(w-ex.w*k)/2-ex.x*k,oy:(h-ex.h*k)/2-ex.y*k,w,h};
    return map;
  }
  const toMap=(x,y)=>({x:x*map.k+map.ox,y:y*map.k+map.oy});
  const fromMap=(x,y)=>({x:(x-map.ox)/map.k,y:(y-map.oy)/map.k});

  function draw(){
    pending=false;
    if(panel.state.collapsed)return;
    const {w,h,dpr}=layout();
    if(!drag)compute();else if(!map)compute();
    ctx.setTransform(dpr,0,0,dpr,0,0);ctx.clearRect(0,0,w,h);
    ctx.fillStyle='#0b1019';ctx.fillRect(0,0,w,h);
    for(const [id,r] of board.regions){
      const o=board.objects.get(id),p=toMap(r.x,r.y);
      ctx.fillStyle=(o?.color||'#7ab8ff')+'33';ctx.strokeStyle=(o?.color||'#7ab8ff')+'aa';ctx.lineWidth=1;
      ctx.fillRect(p.x,p.y,r.w*map.k,r.h*map.k);ctx.strokeRect(p.x+.5,p.y+.5,r.w*map.k,r.h*map.k);
    }
    for(const o of board.objects.values()){
      if(o.type==='edge'||o.type==='set'||(o.parent!==undefined&&o.parent!==null))continue;
      const b=board.layout.boxes.get(o.id);if(!b)continue;
      const p=toMap(b.x,b.y);
      ctx.fillStyle=o.color||o.fill||'#8eaede';ctx.globalAlpha=.75;
      ctx.fillRect(p.x,p.y,Math.max(1.5,b.w*map.k),Math.max(1.5,b.h*map.k));
    }
    ctx.globalAlpha=1;
    for(const m of board.marks){const q=board.markPosition(m),p=toMap(q.x,q.y);ctx.fillStyle='#ffb35c';ctx.beginPath();ctx.arc(p.x,p.y,2.5,0,7);ctx.fill();}
    const l=board.laser;
    if(l?.visible){const p=toMap(l.x,l.y);ctx.fillStyle=l.color||'#40e0d0';ctx.beginPath();ctx.arc(p.x,p.y,3.5,0,7);ctx.fill();}
    const vr=viewRect(),a=toMap(vr.x,vr.y);
    ctx.fillStyle='#ffffff14';ctx.fillRect(a.x,a.y,vr.w*map.k,vr.h*map.k);
    ctx.strokeStyle='#e8f1ff';ctx.lineWidth=1.5;ctx.strokeRect(a.x+.75,a.y+.75,vr.w*map.k-1.5,vr.h*map.k-1.5);
  }
  const schedule=()=>{if(!pending){pending=true;requestAnimationFrame(draw);}};
  for(const name of ['render','view','marks','laser','snapshot'])board.on(name,schedule);
  new ResizeObserver(schedule).observe(canvas);

  const local=e=>{const r=canvas.getBoundingClientRect();return {x:e.clientX-r.left,y:e.clientY-r.top};};
  canvas.onpointerdown=e=>{
    if(e.button!==0)return;
    if(!map)compute();
    const m=local(e),vr=viewRect(),a=toMap(vr.x,vr.y),inside=m.x>=a.x&&m.x<=a.x+vr.w*map.k&&m.y>=a.y&&m.y<=a.y+vr.h*map.k;
    const world=fromMap(m.x,m.y),c=board.viewSummary();
    // Grab the rectangle where it is; a click outside jumps its centre to the pointer and carries on dragging.
    drag={dx:inside?world.x-c.cx:0,dy:inside?world.y-c.cy:0,frozen:{...map}};
    if(!inside)board.setCenter(world.x,world.y);
    canvas.setPointerCapture(e.pointerId);canvas.style.cursor='grabbing';
  };
  canvas.onpointermove=e=>{
    if(!drag)return;
    const m=local(e),saved=map;map=drag.frozen;       // the map stays still while dragging, so the rectangle tracks the pointer
    const world=fromMap(m.x,m.y);map=saved;
    board.setCenter(world.x-drag.dx,world.y-drag.dy);
  };
  const end=()=>{drag=null;canvas.style.cursor='';map=null;schedule();};
  canvas.onpointerup=end;canvas.onpointercancel=end;
  canvas.onwheel=e=>{
    e.preventDefault();e.stopPropagation();
    board.zoomAt(innerWidth/2,innerHeight/2,Math.exp(-e.deltaY*.001));
  };
  schedule();
}
