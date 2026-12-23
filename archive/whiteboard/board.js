import {resolve,route,headGeometry,rootFor,stepPhysics,interpolate,translate,setIndex,setChain,setRegions,moveTargets,minZoom,SET_TITLE} from './engine.js';
import {project,unproject,basis,faceNormal,shade,mix} from './camera.js';

const $=id=>document.getElementById(id);
const NS='http://www.w3.org/2000/svg';
const world=$('world'),canvas=$('canvas');
const objects=new Map(),elements=new Map(),selected=new Set(),selectedMarks=new Set(),locked=new Set(),queue=[];
let physics={},seq=0,running=false,dirty=true,epoch=0,fitOnLoad=true,checkpointAt=0,interacting=0,localLaser=false;
const dragging=new Set();
let marks=[],laser=null,library=[],layout={boxes:new Map(),locals:new Map(),measured:new Map()},presets={},regions=new Map();
const client=crypto.randomUUID();
const storedView=JSON.parse(sessionStorage.getItem('idea-board-view')||'null');
const view={x:innerWidth/2,y:innerHeight/2,z:1,mode:'2d',yaw:0,pitch:0,tx:0,ty:0,tz:0,...(storedView||{})};
const DIST=1400;                       // camera distance in world units; perspective is 1:1 at the target plane
const is3d=()=>view.mode==='3d';
let boxes3d=new Map();                 // screen-space boxes in 3D mode (edges, marks, hit-testing)
const setLayer=svg('g',{id:'sets'}),edgeLayer=svg('g',{id:'edges'}),shapeLayer=svg('g',{id:'shapes'}),marksLayer=svg('g',{id:'marks',class:'marks'}),selLayer=svg('g',{id:'selection-layer'}),laserLayer=svg('g',{id:'laser-layer',class:'laser-layer'}),overlay=svg('g',{id:'overlay'});
world.append(setLayer,edgeLayer,shapeLayer,marksLayer,selLayer,laserLayer,overlay);
const BATCH_COLORS=['#6ee7a0','#ff7a7a','#7ab8ff','#c98bff','#ffb35c'];
const listeners=new Map();
const emit=(name,...a)=>{for(const f of listeners.get(name)||[])f(...a);};
const on=(name,f)=>{if(!listeners.has(name))listeners.set(name,new Set());listeners.get(name).add(f);};

function svg(tag,attrs={}){const e=document.createElementNS(NS,tag);attrsTo(e,attrs);return e;}
function attrsTo(e,attrs){for(const [k,v] of Object.entries(attrs))if(v!==undefined)e.setAttribute(k,v);}
function notify(message){$('toast').textContent=message;$('toast').style.display='block';setTimeout(()=>$('toast').style.display='none',6000);}
const frame=()=>new Promise(resolve=>requestAnimationFrame(resolve));
const isRoot=o=>o.parent===undefined||o.parent===null;

// ---------- text measurement (the only browser-dependent size) ----------
const measureCache=new Map();
function textStyle(div,o){
  div.style.fontSize=(o.size||14)+'px';
  div.style.fontFamily=o.font==='mono'?'ui-monospace,monospace':'system-ui,sans-serif';
  div.style.fontWeight=o.weight||400;
  div.style.textAlign=o.align||'left';
  div.style.lineHeight='1.5';
}
function measureText(o,w){
  const key=JSON.stringify([o.text||'',w,o.size||14,o.font||'sans',o.weight||400]);
  if(measureCache.has(key))return measureCache.get(key);
  const probe=$('measure');probe.style.width=w+'px';textStyle(probe,o);probe.textContent=o.text||'';
  const r={w:Math.ceil(probe.scrollWidth),h:Math.ceil(probe.offsetHeight)};
  if(measureCache.size>5000)measureCache.clear();
  measureCache.set(key,r);return r;
}

// ---------- camera ----------
function cam(){return {tx:view.tx,ty:view.ty,tz:view.tz,yaw:view.yaw,pitch:view.pitch,dist:DIST,zoom:view.z,cx:innerWidth/2,cy:innerHeight/2};}
function setMode(mode){
  if(mode===view.mode)return;
  if(mode==='3d'){const c=viewSummary();view.tx=c.cx;view.ty=c.cy;view.tz=0;}
  else{view.x=innerWidth/2-view.tx*view.z;view.y=innerHeight/2-view.ty*view.z;}
  view.mode=mode;$('mode').classList.toggle('active',mode==='3d');canvas.classList.toggle('three',mode==='3d');
  for(const g of elements.values())g.dataset.signature='';
  dirty=true;transform();
}
function transform(){
  world.setAttribute('transform',is3d()?'':`translate(${view.x} ${view.y}) scale(${view.z})`);
  sessionStorage.setItem('idea-board-view',JSON.stringify(view));
  if(is3d())dirty=true;else{drawMarks();drawHandle();drawLaser();}
  emit('view');
}
function toWorld(sx,sy){
  if(is3d())return unproject(sx,sy,cam(),{x:0,y:0,z:0})||{x:view.tx,y:view.ty};
  return {x:(sx-view.x)/view.z,y:(sy-view.y)/view.z};
}
function toScreen(wx,wy,wz=0){
  if(is3d()){const p=project({x:wx,y:wy,z:wz},cam());return {x:p.x,y:p.y};}
  return {x:wx*view.z+view.x,y:wy*view.z+view.y};
}
function viewSummary(){
  if(is3d())return {cx:view.tx,cy:view.ty,cz:view.tz,zoom:view.z,w:innerWidth/view.z,h:innerHeight/view.z,mode:'3d',yaw:view.yaw,pitch:view.pitch};
  const tl=toWorld(0,0),br=toWorld(innerWidth,innerHeight);return {cx:(tl.x+br.x)/2,cy:(tl.y+br.y)/2,zoom:view.z,w:br.x-tl.x,h:br.y-tl.y,mode:'2d'};
}
function routedBox(o){
  const r=route(o,objects,layout.boxes);if(!r)return null;
  const points=[...r.points];
  if(r.control){
    const [a,b]=r.points,c=r.control;
    for(const axis of ['x','y']){
      const t=(a[axis]-c[axis])/(a[axis]-2*c[axis]+b[axis]);
      if(t>0&&t<1)points.push({x:(1-t)**2*a.x+2*(1-t)*t*c.x+t*t*b.x,y:(1-t)**2*a.y+2*(1-t)*t*c.y+t*t*b.y});
    }
  }
  const x=Math.min(...points.map(p=>p.x)),y=Math.min(...points.map(p=>p.y));
  return {x,y,w:Math.max(...points.map(p=>p.x))-x,h:Math.max(...points.map(p=>p.y))-y};
}
function boxOfId(id){
  const o=objects.get(id);if(!o)return null;
  if(o.type==='edge')return routedBox(o);
  if(o.type==='set'){const r=regions.get(id);return r?{x:r.x,y:r.y,w:r.w,h:r.h}:null;}
  return layout.boxes.get(id)||null;
}
function sceneBox(ids){
  const bounds=[];
  for(const id of ids||objects.keys()){
    const b=boxOfId(id);
    if(b)bounds.push({x:b.x,y:b.y},{x:b.x+b.w,y:b.y+b.h});
  }
  if(!bounds.length)return null;
  const x=Math.min(...bounds.map(p=>p.x)),y=Math.min(...bounds.map(p=>p.y));
  return {x,y,w:Math.max(...bounds.map(p=>p.x))-x,h:Math.max(...bounds.map(p=>p.y))-y};
}
const minZoomNow=()=>minZoom(sceneBox(),innerWidth,innerHeight);
const clampZoom=z=>Math.max(Math.min(.08,minZoomNow()),Math.min(8,z));
function fitTarget(ids){
  const box=sceneBox(ids);if(!box)return null;
  const z=Math.min(1.3,(innerWidth-140)/Math.max(1,box.w),(innerHeight-180)/Math.max(1,box.h));
  if(is3d())return {z,tx:box.x+box.w/2,ty:box.y+box.h/2,tz:0};
  return {z,x:innerWidth/2-(box.x+box.w/2)*z,y:innerHeight/2-(box.y+box.h/2)*z};
}
function viewTargetFor(c){
  if(c.mode)setMode(c.mode);
  else if(c.yaw!==undefined||c.pitch!==undefined)setMode('3d');
  const target={};
  if(c.fit!==undefined)Object.assign(target,fitTarget(c.fit===true?null:c.selected)||{});
  else{
    const current=viewSummary(),z=c.zoom??view.z;
    let cx=current.cx,cy=current.cy,cz=current.cz||0;
    if(c.center){cx=c.center[0];cy=c.center[1];if(c.center.length>2)cz=c.center[2];}
    if(c.by){cx+=c.by[0];cy+=c.by[1];}
    if(is3d())Object.assign(target,{z,tx:cx,ty:cy,tz:cz});
    else Object.assign(target,{z,x:innerWidth/2-cx*z,y:innerHeight/2-cy*z});
  }
  if(is3d()){if(c.yaw!==undefined)target.yaw=c.yaw;if(c.pitch!==undefined)target.pitch=c.pitch;}
  return Object.keys(target).length?target:null;
}
async function animateCamera(target,duration,generation){
  if(!target)return;
  const from={...view},keys=Object.keys(target).filter(k=>typeof target[k]==='number');let start;
  do{
    const now=await frame();if(generation!==undefined&&generation!==epoch)return;
    if(start===undefined)start=now-16;
    const t=duration?Math.min(1,(now-start)/duration):1,ease=1-(1-t)**3;
    for(const k of keys)view[k]=from[k]+(target[k]-from[k])*ease;
    transform();if(is3d())render();
    if(t>=1)break;
  }while(true);
}
function fit(){animateCamera(fitTarget(null),250);}

// ---------- server ----------
async function send(commands){
  const r=await fetch('/commands',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(commands)});
  const data=await r.json();if(!r.ok){notify(data.error);throw Error(data.error);}return data;
}
let lastFull='';
function ack(stage,n,full=false){
  const body={client,stage,seq:n,time:Date.now(),visible:!document.hidden,view:viewSummary()};
  if(full){
    const positions=Object.fromEntries([...objects.values()].filter(isRoot).map(o=>[o.id,{x:o.x||0,y:o.y||0,z:o.z||0,vx:o.vx||0,vy:o.vy||0}]));
    const boxes=new Map(layout.boxes),round=v=>Math.round(v*10)/10;
    for(const o of objects.values())if(o.type==='edge'){
      const b=routedBox(o);if(b)boxes.set(o.id,b);
    }
    for(const [id,r] of regions)boxes.set(id,{x:r.x,y:r.y,w:r.w,h:r.h});
    const reportedBoxes=Object.fromEntries([...boxes].map(([id,b])=>{
      const reported={x:round(b.x),y:round(b.y),w:round(b.w),h:round(b.h)};
      if(b.ox!==undefined){reported.ox=round(b.ox);reported.oy=round(b.oy);}
      return [id,reported];
    }));
    const measured=Object.fromEntries(layout.measured);
    // A 1500-object report is large; repeat it only when something it carries changed (the light ack keeps the view fresh).
    const signature=JSON.stringify([seq,positions,reportedBoxes,measured]);
    if(stage!=='checkpoint'||signature!==lastFull){lastFull=signature;Object.assign(body,{positions,boxes:reportedBoxes,measured});}
  }
  fetch('/ack',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body)}).catch(()=>{});
}
async function post(path,body){
  const r=await fetch(path,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body)});
  const data=await r.json();if(!r.ok){notify(data.error);throw Error(data.error);}return data;
}
const postMark=body=>post('/marks',body);

// ---------- drawing ----------
const signatureOf=(o,local)=>JSON.stringify([o,local.w,local.h],(k,v)=>k==='box'||k==='measured'?undefined:v);
function styleAttrs(o,defaultFill){
  const a={stroke:o.color||'#8eaede','stroke-width':o.strokeWidth??1.6,fill:o.fill??defaultFill};
  if(o.dash)a['stroke-dasharray']=o.dash.join(' ');
  return a;
}
function drawHeads(g,o,color,strokeWidth,start,end,tangentStart,tangentEnd){
  const size=Math.max(13,strokeWidth*5+9);
  const heads=[[o.head??'none',end,tangentEnd,1],[o.tail??'none',start,{x:-tangentStart.x,y:-tangentStart.y},-1]];
  const trimmed={start:{...start},end:{...end}};
  for(const [kind,tip,dir,which] of heads){
    if(!kind||kind==='none')continue;
    const geometry=headGeometry(kind,tip,dir,size);
    for(const s of geometry.shapes)g.append(svg(s.tag,{class:'head',stroke:color,'stroke-width':strokeWidth,fill:s.filled?color:'none','stroke-linejoin':'round',...s.attrs}));
    const target=which===1?trimmed.end:trimmed.start;
    target.x-=dir.x*geometry.trim;target.y-=dir.y*geometry.trim;
  }
  return trimmed;
}
function pathFor(points,control,closed,smooth){
  if(control)return `M${points[0].x} ${points[0].y}Q${control.x} ${control.y} ${points[1].x} ${points[1].y}`;
  if(smooth&&points.length>2){
    // Catmull-Rom → cubic Bézier
    const pts=closed?[points[points.length-1],...points,points[0],points[1]]:[points[0],...points,points[points.length-1]];
    let d=`M${pts[1].x} ${pts[1].y}`;
    for(let i=1;i<pts.length-2;i++){
      const p0=pts[i-1],p1=pts[i],p2=pts[i+1],p3=pts[i+2];
      d+=`C${p1.x+(p2.x-p0.x)/6} ${p1.y+(p2.y-p0.y)/6} ${p2.x-(p3.x-p1.x)/6} ${p2.y-(p3.y-p1.y)/6} ${p2.x} ${p2.y}`;
    }
    return d+(closed?'Z':'');
  }
  return points.map((p,i)=>(i?'L':'M')+p.x+' '+p.y).join(' ')+(closed?'Z':'');
}
const textCtx=document.createElement('canvas').getContext('2d');
function labelAt(g,text,x,y,color,o={}){
  const size=o.labelSize??16,t=svg('text',{x,y:y+size*.35,fill:color,'text-anchor':'middle',class:'edge-label'});
  t.style.fontSize=size+'px';t.style.fontWeight=600;t.textContent=text;
  textCtx.font=`600 ${size}px system-ui`;
  const w=textCtx.measureText(text).width+16;
  g.append(svg('rect',{class:'label-plate',x:x-w/2,y:y-size*.85,width:w,height:size*1.7,rx:size*.45}),t);
}
function drawEdge(g,o,boxes=layout.boxes){
  const r=route(o,objects,boxes);if(!r)return;
  const color=o.color||'#8eaede',strokeWidth=o.strokeWidth??2;
  const trimmed=drawHeads(g,o,color,strokeWidth,r.start,r.end,r.tangentStart,r.tangentEnd);
  const points=[...r.points];points[0]=trimmed.start;points[points.length-1]=trimmed.end;
  const d=pathFor(points,r.control);
  g.append(svg('path',{class:'hit',d}));
  g.append(svg('path',{class:'shape',d,fill:'none',...styleAttrs(o,'none'),'stroke-width':strokeWidth,'stroke-linecap':'round','stroke-linejoin':'round'}));
  if(o.label){
    let mid;
    if(r.control)mid={x:.25*r.start.x+.5*r.control.x+.25*r.end.x,y:.25*r.start.y+.5*r.control.y+.25*r.end.y};
    else if(points.length===4)mid={x:(points[1].x+points[2].x)/2,y:(points[1].y+points[2].y)/2};
    else mid={x:(r.start.x+r.end.x)/2,y:(r.start.y+r.end.y)/2};
    labelAt(g,o.label,mid.x,mid.y,color,o);
  }
}
function drawPolyline(g,o){
  const raw=(o.points||[[0,0],[120,0]]).map(p=>({x:p[0],y:p[1]})),n=raw.length;
  const color=o.color||'#8eaede',strokeWidth=o.strokeWidth??1.6;
  const unit=(p,q)=>{const dx=q.x-p.x,dy=q.y-p.y,d=Math.hypot(dx,dy)||1;return {x:dx/d,y:dy/d};};
  const trimmed=drawHeads(g,o,color,strokeWidth,raw[0],raw[n-1],unit(raw[0],raw[1]||raw[0]),unit(raw[n-2]||raw[0],raw[n-1]));
  const points=[...raw];points[0]=trimmed.start;points[n-1]=trimmed.end;
  g.append(svg('path',{class:'shape',d:pathFor(points,null,false,o.smooth),...styleAttrs(o,'none'),fill:'none','stroke-linecap':'round','stroke-linejoin':'round'}));
}
function drawText(g,o,local){
  const fo=svg('foreignObject',{width:local.w,height:local.h});
  const div=document.createElement('div');div.className='text';textStyle(div,o);div.style.color=o.color||'#dde5f1';div.style.width=local.w+'px';div.style.height=local.h+'px';
  div.textContent=o.text||'';fo.append(div);g.append(fo);
}
function draw(o){
  let g=elements.get(o.id);
  if(!g){g=svg('g',{'data-id':o.id});elements.set(o.id,g);}
  const parentEl=o.type==='edge'?edgeLayer:isRoot(o)?shapeLayer:elements.get(o.parent)||shapeLayer;
  if(g.parentNode!==parentEl)parentEl.append(g);
  const local=layout.locals.get(o.id)||{x:o.x||0,y:o.y||0,w:0,h:0,bx:0,by:0};
  attrsTo(g,{class:'object '+o.type+(selected.has(o.id)?' selected':''),opacity:o.opacity??1});
  if(o.type==='edge'){g.removeAttribute('transform');g.replaceChildren();drawEdge(g,o);return;}
  g.setAttribute('transform',`translate(${local.x} ${local.y})`);
  const signature=signatureOf(o,local);
  if(g.dataset.signature===signature)return;
  g.dataset.signature=signature;
  // Keep child groups; rebuild only this object's own geometry (children are separate <g data-id> elements).
  for(const child of [...g.children])if(!child.dataset?.id&&!child.classList.contains("selection")&&!child.classList.contains("handle"))child.remove();
  const own=[];
  const w=local.w,h=local.h,bx=local.bx,by=local.by;
  if(o.type==='rect')own.push(svg('rect',{class:'shape',width:w,height:h,rx:o.rx??0,...styleAttrs(o,'#192435')}));
  else if(o.type==='ellipse')own.push(svg('ellipse',{class:'shape',cx:w/2,cy:h/2,rx:w/2,ry:h/2,...styleAttrs(o,o.color||'#8eaede')}));
  else if(o.type==='polygon')own.push(svg('path',{class:'shape',d:pathFor((o.points||[]).map(p=>({x:p[0],y:p[1]})),null,true,o.smooth),...styleAttrs(o,o.color||'#8eaede'),'stroke-linejoin':'round'}));
  else if(o.type==='polyline'){const tmp=svg('g');drawPolyline(tmp,o);own.push(...tmp.children);}
  else if(o.type==='text'){const tmp=svg('g');drawText(tmp,o,local);own.push(...tmp.children);}
  else if(o.type==='group'){
    if(o.outline||o.title){
      own.push(svg('rect',{class:'shape outline',x:bx-20,y:by-28,width:w+40,height:h+48,rx:15,fill:'none',stroke:o.color||'#8eaede','stroke-width':o.strokeWidth??1.6,'stroke-dasharray':'7 5'}));
      if(o.title){const t=svg('text',{x:bx-9,y:by-36,fill:o.color||'#8eaede'});t.textContent=o.title;own.push(t);}
    }else own.push(svg('rect',{class:'hit',x:bx,y:by,width:w,height:h,fill:'transparent',stroke:'none'}));
    const m=layout.measured.get(o.id);
    if(m?.overflow)own.push(svg('rect',{class:'overflow',x:bx,y:by,width:w,height:h,fill:'none'}));
  }
  const m=layout.measured.get(o.id);
  if(o.type==='text'&&m?.overflow)own.push(svg('rect',{class:'overflow',x:0,y:0,width:w,height:h,fill:'none'}));
  g.prepend(...own);
}
const RESIZABLE=new Set(['rect','ellipse','text','group','set']);
const HANDLES=[['nw',0,0],['n',.5,0],['ne',1,0],['e',1,.5],['se',1,1],['s',.5,1],['sw',0,1],['w',0,.5]];
function resizableBox(id){
  const o=objects.get(id);if(!o||!RESIZABLE.has(o.type)||!isRoot(o))return null;
  if(o.type==='group'&&!o.preset&&o.layout===undefined&&!o.outline)return null;
  if(o.type==='ellipse'&&o.preset)return null;
  return boxOfId(id);
}
function drawHandle(){
  selLayer.replaceChildren();
  if(is3d())return;
  const z=view.z,pad=4/z;
  for(const id of selected){
    const o=objects.get(id),b=boxOfId(id);if(!o||!b||o.type==='edge'||o.type==='set')continue;
    selLayer.append(svg('rect',{class:'selection',x:b.x-pad,y:b.y-pad,width:b.w+2*pad,height:b.h+2*pad,rx:6/z,fill:'none','stroke-width':1.5/z,'stroke-dasharray':`${5/z} ${4/z}`}));
  }
  if(selected.size!==1||selectedMarks.size)return;
  const id=[...selected][0],o=objects.get(id);if(!o)return;
  if(o.type==='edge'){
    const r=route(o,objects,layout.boxes);if(!r)return;
    for(const [end,p] of [['from',r.start],['to',r.end]])selLayer.append(svg('circle',{class:'edge-end','data-end':end,'data-edge':id,cx:p.x,cy:p.y,r:7/z,'stroke-width':2/z}));
    return;
  }
  const b=resizableBox(id);if(!b)return;
  const s=10/z;
  for(const [dir,fx,fy] of HANDLES)selLayer.append(svg('rect',{class:'handle','data-dir':dir,'data-handle':id,x:b.x+b.w*fx-s/2,y:b.y+b.h*fy-s/2,width:s,height:s,rx:s/4,'stroke-width':1/z}));
}
function markPosition(m){
  let x=m.x,y=m.y;
  const box=m.target&&objects.has(m.target)&&layout.boxes.get(m.target);
  if(box&&m.offset){x=box.ox+m.offset[0];y=box.oy+m.offset[1];}
  return {x,y};
}
function drawMarks(){
  marksLayer.replaceChildren();
  const batches=[...new Set(marks.map(m=>m.batch))].sort((a,b)=>a-b),z=is3d()?1:view.z;
  for(const m of marks){
    const rank=batches.length-1-batches.indexOf(m.batch);
    const color=BATCH_COLORS[(m.batch-1)%BATCH_COLORS.length];
    const opacity=m.read?Math.max(.12,.55-rank*.12):.95;
    let {x,y}=markPosition(m);
    if(is3d()){const p=toScreen(x,y,0);x=p.x;y=p.y;}
    const g=svg('g',{class:'mark'+(selectedMarks.has(m.id)?' selected':''),'data-mark':m.id,opacity,transform:`translate(${x} ${y}) scale(${1/z})`});
    if(selectedMarks.has(m.id))g.append(svg('circle',{class:'ring',r:17}));
    g.append(svg('circle',{r:12,fill:color,stroke:'#0a0e16','stroke-width':2}));
    const t=svg('text',{y:4,'text-anchor':'middle',fill:'#0a0e16'});t.textContent=m.n;g.append(t);
    if(m.note){const n=svg('text',{x:18,y:4,fill:color,class:'note'});n.textContent=m.note;g.append(n);}
    marksLayer.append(g);
  }

  $('marks-chip').hidden=!marks.length;
  $('marks-count').textContent=marks.filter(m=>!m.read).length+' unread · '+marks.length+' marks';
}
function drawLaser(){
  laserLayer.replaceChildren();
  if(!laser?.visible)return;
  const z=is3d()?1:view.z,color=laser.color||'#40e0d0';
  const pt=(x,y)=>is3d()?toScreen(x,y,0):{x,y};
  const trail=(laser.trail||[]).slice(-48);
  if(laser.held&&trail.length>1){
    const d=trail.map((p,i)=>{const q=pt(p[0],p[1]);return (i?'L':'M')+q.x+' '+q.y;}).join(' ');
    laserLayer.append(svg('path',{class:'trail',d,fill:'none',stroke:color,'stroke-width':4/z,'stroke-linecap':'round','stroke-linejoin':'round',opacity:.55}));
  }
  const p=pt(laser.x,laser.y),g=svg('g',{class:'laser'+(laser.held?' held':''),transform:`translate(${p.x} ${p.y}) scale(${1/z})`});
  g.append(svg('circle',{class:'halo',r:22,fill:color,opacity:.22}),svg('circle',{r:9,fill:color,stroke:'#fff','stroke-width':2}));
  laserLayer.append(g);
}
// Sets paint behind everything: a tinted region, a frame and a title tab, outermost first.
function drawSets(){
  setLayer.replaceChildren();
  if(is3d())return;
  const items=[...regions].map(([id,r])=>[objects.get(id),r]).filter(([o])=>o).sort((a,b)=>a[1].depth-b[1].depth);
  for(const [o,r] of items){
    const color=o.color||'#7ab8ff',g=svg('g',{'data-id':o.id,class:'object set-region'+(selected.has(o.id)?' selected':'')});
    g.append(svg('rect',{class:'fillrect',x:r.x,y:r.y,width:r.w,height:r.h,rx:16,fill:color,'fill-opacity':.1}));
    g.append(svg('rect',{class:'frame',x:r.x,y:r.y,width:r.w,height:r.h,rx:16,stroke:color}));
    const title=o.title||'Set',size=15;
    textCtx.font=`650 ${size}px system-ui`;
    const tw=Math.min(r.w-20,textCtx.measureText(title).width+26);
    const tab=svg('g',{class:'tab'});
    tab.append(svg('rect',{class:'tabbg',x:r.x,y:r.y,width:tw,height:SET_TITLE-4,rx:12,fill:color,'fill-opacity':.28,stroke:color,'stroke-width':1}));
    const t=svg('text',{class:'title',x:r.x+13,y:r.y+(SET_TITLE-4)/2+size*.35,fill:'#eef4ff'});t.textContent=title;
    tab.append(t);g.append(tab);
    setLayer.append(g);
  }
}
function orderedObjects(){
  // Parents before children so DOM parents exist; roots in registry order, children in `children` order.
  const out=[];const visit=id=>{const o=objects.get(id);if(!o)return;out.push(o);for(const c of o.children||[])visit(c);};
  for(const o of objects.values())if(isRoot(o)&&o.type!=='edge'&&o.type!=='set')visit(o.id);
  for(const o of objects.values())if(o.type==='edge')out.push(o);
  return out;
}
function render(){
  for(const [id,g] of elements)if(!objects.has(id)){g.remove();elements.delete(id);selected.delete(id);}
  layout=resolve(objects,measureText);
  regions=setRegions(objects,layout.boxes);
  if(is3d())render3d();
  else{
    for(const o of orderedObjects())draw(o);
    // DOM order follows children order for z-ordering.
    for(const o of objects.values())if(o.type==='group')for(const c of o.children||[]){const el=elements.get(c);if(el&&el.parentNode===elements.get(o.id))elements.get(o.id).append(el);}
  }
  drawSets();drawMarks();drawHandle();drawLaser();
  $('counts').textContent=`${objects.size} objects${queue.length?' · '+queue.length+' queued':''}`;
  $('physics').textContent=physics.enabled?'Motion on':'Motion off';
  emit('render');
  dirty=false;
}
// 3D: faces and edges project point by point; laid-out groups, text, rects and ellipses are billboards
// placed at their projected origin. Everything is painter-sorted by depth into one flat layer.
function elementFor(o){let g=elements.get(o.id);if(!g){g=svg('g',{'data-id':o.id});elements.set(o.id,g);}return g;}
function descendantsOf(o,out=[]){for(const c of o.children||[]){const child=objects.get(c);if(child){out.push(child);descendantsOf(child,out);}}return out;}
function render3d(){
  const C=cam(),units=[],boxes=new Map(),depths=new Map();
  const visit=(o,off)=>{
    const ox=off.x+(o.x||0),oy=off.y+(o.y||0),oz=off.z+(o.z||0),g=elementFor(o);
    if(o.type==='group'&&!o.layout){
      g.replaceChildren();g.removeAttribute('transform');g.dataset.signature='';
      for(const c of o.children||[]){const child=objects.get(c);if(child)visit(child,{x:ox,y:oy,z:oz});}
      const kids=(o.children||[]).map(c=>boxes.get(c)).filter(Boolean);
      if(kids.length){const x=Math.min(...kids.map(b=>b.x)),y=Math.min(...kids.map(b=>b.y));boxes.set(o.id,{x,y,w:Math.max(...kids.map(b=>b.x+b.w))-x,h:Math.max(...kids.map(b=>b.y+b.h))-y,ox:x,oy:y});}
      const childDepths=(o.children||[]).map(c=>depths.get(c)).filter(d=>d!==undefined);
      if(childDepths.length)depths.set(o.id,Math.max(...childDepths));
      if((o.outline||o.title)&&boxes.has(o.id)){
        const b=boxes.get(o.id),S=project({x:ox,y:oy,z:oz},C).scale||view.z;
        attrsTo(g,{class:'object group'+(selected.has(o.id)?' selected':''),opacity:o.opacity??1});
        g.append(svg('rect',{class:'shape outline',x:b.x-20*S,y:b.y-28*S,width:b.w+40*S,height:b.h+48*S,rx:15*S,fill:'none',stroke:o.color||'#8eaede','stroke-width':(o.strokeWidth??1.6)*S,'stroke-dasharray':`${7*S} ${5*S}`}));
        if(o.title){const t=svg('text',{x:b.x-9*S,y:b.y-36*S,fill:o.color||'#8eaede'});t.style.fontSize=(13*S)+'px';t.textContent=o.title;g.append(t);}
        units.push({depth:(depths.get(o.id)??project({x:ox,y:oy,z:oz},C).depth)+1,el:g});
      }else g.remove();
      return;
    }
    if(o.type==='polygon'||o.type==='polyline'){
      const pts=(o.points||[]).map(p=>({x:ox+p[0],y:oy+p[1],z:oz+(p[2]||0)})),proj=pts.map(p=>project(p,C));
      if(!proj.length)return;
      const depth=proj.reduce((s,p)=>s+p.depth,0)/proj.length;
      g.replaceChildren();g.removeAttribute('transform');g.dataset.signature='';
      attrsTo(g,{class:'object '+o.type+(selected.has(o.id)?' selected':''),opacity:o.opacity??1});
      if(o.type==='polygon'){
        const base=o.fill??o.color??'#8eaede',fill=base==='none'?'none':mix(base,shade(faceNormal(pts),C));
        g.append(svg('path',{class:'shape',d:pathFor(proj,null,true,o.smooth),...styleAttrs(o,base),fill,'stroke-linejoin':'round'}));
      }else{const tmp=svg('g');drawPolyline(tmp,{...o,points:proj.map(p=>[p.x,p.y])});g.append(...tmp.children);}
      const xs=proj.map(p=>p.x),ys=proj.map(p=>p.y),x=Math.min(...xs),y=Math.min(...ys);
      boxes.set(o.id,{x,y,w:Math.max(...xs)-x,h:Math.max(...ys)-y,ox:x,oy:y,pts:proj});
      depths.set(o.id,depth);units.push({depth,el:g});return;
    }
    const P=project({x:ox,y:oy,z:oz},C);
    draw(o);for(const d of descendantsOf(o))draw(d);
    for(const d of descendantsOf(o))if(d.type==='group')for(const c of d.children||[]){const el=elements.get(c);if(el&&el.parentNode===elements.get(d.id))elements.get(d.id).append(el);}
    g.setAttribute('transform',`translate(${P.x} ${P.y}) scale(${P.scale})`);
    const local=layout.locals.get(o.id)||{bx:0,by:0,w:0,h:0},ob=layout.boxes.get(o.id);
    boxes.set(o.id,{x:P.x+local.bx*P.scale,y:P.y+local.by*P.scale,w:local.w*P.scale,h:local.h*P.scale,ox:P.x,oy:P.y});
    for(const d of descendantsOf(o)){const lb=layout.boxes.get(d.id);if(lb&&ob)boxes.set(d.id,{x:P.x+(lb.x-ob.ox)*P.scale,y:P.y+(lb.y-ob.oy)*P.scale,w:lb.w*P.scale,h:lb.h*P.scale,ox:P.x+(lb.ox-ob.ox)*P.scale,oy:P.y+(lb.oy-ob.oy)*P.scale});}
    depths.set(o.id,P.depth);for(const d of descendantsOf(o))depths.set(d.id,P.depth);
    units.push({depth:P.depth,el:g});
  };
  for(const o of objects.values())if(isRoot(o)&&o.type!=='edge'&&o.type!=='set')visit(o,{x:0,y:0,z:0});
  const projected=a=>Array.isArray(a)?(p=>[p.x,p.y])(project({x:a[0],y:a[1],z:a[2]||0},C)):a;
  const anchorDepth=a=>Array.isArray(a)?project({x:a[0]||0,y:a[1]||0,z:a[2]||0},C).depth:(()=>{const id=typeof a==='string'?a:a?.id;return id!=null&&depths.has(id)?depths.get(id):null;})();
  for(const o of objects.values())if(o.type==='edge'){
    const g=elementFor(o);g.removeAttribute('transform');g.replaceChildren();g.dataset.signature='';
    attrsTo(g,{class:'object edge'+(selected.has(o.id)?' selected':''),opacity:o.opacity??1});
    drawEdge(g,{...o,from:projected(o.from),to:projected(o.to)},boxes);
    const ds=[anchorDepth(o.from),anchorDepth(o.to)].filter(Number.isFinite);
    units.push({depth:ds.length?ds.reduce((s,d)=>s+d,0)/ds.length:DIST,el:g});
  }
  units.sort((a,b)=>b.depth-a.depth);
  for(const u of units)shapeLayer.append(u.el);
  boxes3d=boxes;
}

// ---------- command execution ----------
async function execute(e,generation){
  const c=e.command||{};
  if(e.presets)presets=e.presets;
  const clampTime=v=>{const n=+v;return Number.isFinite(n)?Math.min(10000,Math.max(0,n)):0;};
  const duration=clampTime(e.duration),stagger=clampTime(e.stagger);
  if(e.op==='view'){
    $('activity').textContent='view';
    await animateCamera(viewTargetFor({...c,selected:e.selected}),duration,generation);
    if(generation!==epoch)return;
    seq=e.seq;ack('firstFrame',seq);ack('done',seq,queue.length===0);$('activity').textContent='Ready';dirty=true;return;
  }
  const old=new Map();
  const targets=e.patch.upsert.map(o=>{
    const current=objects.get(o.id);if(!current)return o;
    if(e.op==='undo'||e.op==='redo')return o;
    const next={...current};for(const field of e.patch.fields[o.id]||[])next[field]=o[field];
    if(e.op==='move'){
      if(c.by){
        next.x=(current.x||0)+c.by[0];next.y=(current.y||0)+c.by[1];
        if(c.by.length===3&&c.by[2])next.z=(current.z||0)+c.by[2];else if(current.z===undefined)delete next.z;
      }else{next.x=o.x;next.y=o.y;if(o.z!==undefined)next.z=o.z;}
    }
    if(e.op==='impulse'&&c.velocity){next.vx=(current.vx||0)+c.velocity[0];next.vy=(current.vy||0)+c.velocity[1];}
    return next;
  });
  const removes=e.patch.remove,ids=[...new Set([...targets.map(o=>o.id),...removes])];
  const spread=Math.min(stagger,1000/Math.max(1,ids.length-1)),total=duration+spread*Math.max(0,ids.length-1);
  const motionLocks=new Set();
  for(const id of ids){
    if(objects.has(id))old.set(id,structuredClone(objects.get(id)));
    if(['move','layout','create','remove','clear','undo','redo','reparent','group','ungroup'].includes(e.op)){const root=rootFor(id,objects);locked.add(root);motionLocks.add(root);}
  }
  for(const o of targets)if(!objects.has(o.id))objects.set(o.id,{...o,opacity:duration?0:(o.opacity??1)});
  physics={...e.patch.physics};
  $('activity').textContent=`${e.op} · ${ids.length||e.selected.length} objects`;
  let start,first=false;
  do{
    const now=await frame();if(generation!==epoch)return;if(start===undefined)start=now-16;
    const elapsed=now-start;
    for(let index=0;index<ids.length;index++){
      const id=ids[index],before=old.get(id),after=targets.find(o=>o.id===id);
      const t=duration?Math.max(0,Math.min(1,(elapsed-index*spread)/duration)):(elapsed>=index*spread?1:0),ease=1-(1-t)**3;
      if(removes.includes(id)){
        if(t>=1)objects.delete(id);else if(before)objects.set(id,{...before,opacity:(before.opacity??1)*(1-ease)});
      }else if(after){
        if(!before)objects.set(id,{...after,opacity:(after.opacity??1)*ease});
        else{
          const next={...objects.get(id)};const fields=['undo','redo'].includes(e.op)?Object.keys(after):e.patch.fields[id]||[];
          for(const k of fields)next[k]=interpolate(before[k]??after[k],after[k],ease);
          objects.set(id,next);
        }
      }
    }
    dirty=true;render();
    if(first===false){first=true;requestAnimationFrame(()=>{if(generation===epoch)ack('firstFrame',e.seq);});}
    if(elapsed>=total)break;
  }while(true);
  for(const o of targets){
    if(!old.has(o.id)||['undo','redo'].includes(e.op))objects.set(o.id,structuredClone(o));
    else{const current=objects.get(o.id);for(const k of e.patch.fields[o.id]||[]){if(o[k]===undefined)delete current[k];else current[k]=structuredClone(o[k]);}}
  }
  for(const id of removes)objects.delete(id);
  for(const id of motionLocks)if(!dragging.has(id))locked.delete(id);
  dirty=true;render();seq=e.seq;
  await frame();if(generation!==epoch)return;
  ack('done',seq,queue.length===0);$('activity').textContent='Ready';
}
async function drain(){
  if(running)return;running=true;const generation=epoch;
  try{while(queue.length&&generation===epoch)await execute(queue.shift(),generation);}
  catch(e){notify(e.message);console.error(e);}
  finally{if(generation===epoch)running=false;}
}

// ---------- stream ----------
const stream=new EventSource('/events');
stream.onopen=()=>$('connection').textContent='connected';
stream.onerror=()=>$('connection').textContent='reconnecting';
stream.addEventListener('snapshot',async e=>{
  epoch++;running=false;queue.length=0;locked.clear();dragging.clear();
  const data=JSON.parse(e.data);
  await document.fonts.ready;measureCache.clear();
  objects.clear();for(const [id,o] of Object.entries(data.scene.objects))objects.set(id,o);
  physics=data.scene.physics;seq=data.seq;marks=data.marks||[];presets=data.presets||{};laser=data.laser||null;library=data.library||[];
  dirty=true;render();
  if(fitOnLoad){if(!storedView)fit();fitOnLoad=false;}
  ack('snapshot',seq);
  emit('snapshot');emit('library');emit('laser');
});
stream.addEventListener('marks',e=>{marks=JSON.parse(e.data);for(const id of [...selectedMarks])if(!marks.some(m=>m.id===id))selectedMarks.delete(id);drawMarks();drawHandle();emit('marks');});
stream.addEventListener('laser',e=>{const next=JSON.parse(e.data);if(!(localLaser&&next.by===client))laser=next;drawLaser();emit('laser');});
stream.addEventListener('library',e=>{library=JSON.parse(e.data);emit('library');});
stream.onmessage=e=>{queue.push(JSON.parse(e.data));drain();};

let previous=performance.now();
function tick(now){
  const elapsed=(now-previous)/1000;previous=now;
  if(!is3d()&&stepPhysics(objects,physics,elapsed,locked,layout.boxes))dirty=true;
  if(dirty)render();
  if(!running&&!queue.length&&!interacting&&now-checkpointAt>1500){checkpointAt=now;ack('checkpoint',seq,true);}
  requestAnimationFrame(tick);
}
requestAnimationFrame(tick);

// ---------- the board API shared with tools and panels ----------
const SET_COLORS=['#7ab8ff','#6ee7a0','#ffb35c','#c98bff','#ff7a9c','#ffd479','#5fd6d6','#a0a8ff'];
const tools=new Map();let activeTool=null;
const rootOf=raw=>raw==null?null:rootFor(raw,objects);
function pick(e,{inner=false}={}){
  const el=e.target.closest?.('[data-id]');if(!el)return null;
  const raw=el.dataset.id;return inner?raw:rootOf(raw);
}
function select(ids,mode='replace'){
  const list=[].concat(ids??[]);
  if(mode==='replace'){selected.clear();selectedMarks.clear();}
  for(const id of list){
    if(mode==='toggle'&&selected.has(id))selected.delete(id);else selected.add(id);
  }
  dirty=true;emit('selection');
}
function selectMarks(ids,mode='replace'){
  if(mode==='replace'){selected.clear();selectedMarks.clear();}
  for(const id of [].concat(ids)){if(mode==='toggle'&&selectedMarks.has(id))selectedMarks.delete(id);else selectedMarks.add(id);}
  dirty=true;emit('selection');
}
const clearSelection=()=>{if(selected.size||selectedMarks.size){selected.clear();selectedMarks.clear();dirty=true;emit('selection');}};
let idCounter=0;
function newId(prefix){
  let id;do{id=prefix+'-'+Date.now().toString(36)+(idCounter++).toString(36);}while(objects.has(id));
  return id;
}
// Smallest set whose region contains the world point, ignoring `except` ids; null when none.
function setAt(p,except=new Set()){
  let best=null,area=Infinity;
  for(const [id,r] of regions){
    if(except.has(id))continue;
    if(p.x>=r.x&&p.x<=r.x+r.w&&p.y>=r.y&&p.y<=r.y+r.h&&r.w*r.h<area){best=id;area=r.w*r.h;}
  }
  return best;
}
function centerOn(box,{zoom,duration=300}={}){
  if(!box)return;
  const z=clampZoom(zoom??view.z),cx=box.x+box.w/2,cy=box.y+box.h/2;
  animateCamera(is3d()?{z,tx:cx,ty:cy}:{z,x:innerWidth/2-cx*z,y:innerHeight/2-cy*z},duration);
}
// Pan so a world point is the viewport centre (instant, used by the minimap).
function setCenter(cx,cy){
  if(is3d()){view.tx=cx;view.ty=cy;}else{view.x=innerWidth/2-cx*view.z;view.y=innerHeight/2-cy*view.z;}
  transform();
}
function zoomAt(sx,sy,factor){
  const z=clampZoom(view.z*factor);
  if(!is3d()){view.x=sx-(sx-view.x)*z/view.z;view.y=sy-(sy-view.y)*z/view.z;}
  view.z=z;transform();
}
function panBy(dx,dy){
  if(is3d()){const b=basis(view.yaw,view.pitch),k=1/view.z;view.tx-=(dx*b.right.x+dy*b.up.x)*k;view.ty-=(dx*b.right.y+dy*b.up.y)*k;view.tz-=(dx*b.right.z+dy*b.up.z)*k;}
  else{view.x+=dx;view.y+=dy;}
  transform();
}
function setTool(id){
  const next=tools.get(id)||tools.get('select');if(!next||next===activeTool)return;
  activeTool?.deactivate();activeTool=next;
  canvas.classList.remove('tool-laser','tool-create','tool-mark','tool-connector');
  if(activeTool.cursor)canvas.classList.add(activeTool.cursor);
  document.body.dataset.tool=activeTool.constructor.id;
  $('tool-chip').textContent=activeTool.constructor.label;
  activeTool.activate();dirty=true;emit('tool',activeTool);
}
const board={
  objects,selected,selectedMarks,view,canvas,overlay,tools,dragging,locked,SET_COLORS,
  get layout(){return layout;},get regions(){return regions;},get marks(){return marks;},get laser(){return laser;},get library(){return library;},get presets(){return presets;},
  get tool(){return activeTool;},get client(){return client;},
  get localLaser(){return localLaser;},set localLaser(v){localLaser=!!v;},
  toWorld,toScreen,send,post,notify,on,emit,select,selectMarks,clearSelection,newId,pick,setAt,centerOn,setCenter,zoomAt,panBy,setTool,
  boxOfId,sceneBox,routedBox,markPosition,viewSummary,is3d,rootOf,clampZoom,cam,
  edgeBox:routedBox,setLaser(next){laser=next;drawLaser();emit('laser');},
  redraw(){dirty=true;},
  // Resolves once this tab has applied the server's command number n (or after 3 s), so a drag lock is not dropped early.
  applied(n){return new Promise(res=>{const t=Date.now(),f=()=>seq>=n||Date.now()-t>3000?res():setTimeout(f,30);f();});},
  begin(){interacting++;},end(){interacting=Math.max(0,interacting-1);},
  nextSetColor(){let n=0;for(const o of objects.values())if(o.type==='set')n++;return SET_COLORS[n%SET_COLORS.length];},
  worldCenter(){const s=viewSummary();return {x:s.cx,y:s.cy};},
};
window.board=board;

// ---------- canvas input: pan, orbit, zoom, radial menu; the active tool owns the left button ----------
const PAN_GAIN=1.3;
let nav=null,lastDown=null;
canvas.oncontextmenu=e=>e.preventDefault();
canvas.ondragstart=e=>e.preventDefault();
document.addEventListener('dragstart',e=>{if(!e.target.closest?.('[data-native-drag]'))e.preventDefault();});
document.addEventListener('selectstart',e=>{if(!e.target.closest?.('input,textarea,[contenteditable]'))e.preventDefault();});
canvas.onpointerdown=e=>{
  if(e.button===1){
    e.preventDefault();nav={mode:'pan',lastX:e.clientX,lastY:e.clientY};
    canvas.classList.add('panning');canvas.setPointerCapture(e.pointerId);emit('dismiss');return;
  }
  if(e.button===2){
    nav={mode:'right',sx:e.clientX,sy:e.clientY,lastX:e.clientX,lastY:e.clientY,moved:false};
    canvas.setPointerCapture(e.pointerId);return;
  }
  if(e.button!==0)return;
  emit('dismiss');
  nav={mode:'tool'};try{canvas.setPointerCapture(e.pointerId);}catch{}   // synthetic events (the browser test) have no live pointer
  const w=toWorld(e.clientX,e.clientY),now=performance.now();
  // The browser's own dblclick is lost when a click redraws the element under it, so double clicks are timed here.
  const again=lastDown&&now-lastDown.t<400&&Math.hypot(e.clientX-lastDown.x,e.clientY-lastDown.y)<6;
  lastDown=again?null:{t:now,x:e.clientX,y:e.clientY};
  activeTool?.pointerdown(e,w);
  if(again)setTimeout(()=>activeTool?.dblclick?.(e,w),0);   // after the browser's own mousedown focus change, or an editor would lose focus at once
};
canvas.onpointermove=e=>{
  if(nav?.mode==='pan'){
    const dx=e.clientX-nav.lastX,dy=e.clientY-nav.lastY;nav.lastX=e.clientX;nav.lastY=e.clientY;
    panBy(dx*PAN_GAIN,dy*PAN_GAIN);return;
  }
  if(nav?.mode==='right'){
    if(!nav.moved&&Math.hypot(e.clientX-nav.sx,e.clientY-nav.sy)>6)nav.moved=true;
    if(nav.moved&&is3d()){
      view.yaw=(view.yaw+(e.clientX-nav.lastX)*.4)%360;view.pitch=Math.max(-85,Math.min(85,view.pitch+(e.clientY-nav.lastY)*.4));transform();
    }
    nav.lastX=e.clientX;nav.lastY=e.clientY;return;
  }
  activeTool?.pointermove(e,toWorld(e.clientX,e.clientY));
};
canvas.onpointerup=e=>{
  const state=nav;nav=null;canvas.classList.remove('panning');
  if(state?.mode==='right'){if(!state.moved)emit('radial',state.sx,state.sy);return;}
  if(state?.mode==='tool')activeTool?.pointerup(e,toWorld(e.clientX,e.clientY));
};
canvas.onpointercancel=()=>{const state=nav;nav=null;canvas.classList.remove('panning');if(state?.mode==='tool')activeTool?.pointercancel();};
canvas.onauxclick=e=>e.preventDefault();
canvas.onwheel=e=>{e.preventDefault();zoomAt(e.clientX,e.clientY,Math.exp(-e.deltaY*.001));};
$('mode').onclick=()=>setMode(is3d()?'2d':'3d');

// ---------- editing text ----------
function editableTextOf(id){
  // Returns {target, key} for the text a double-click should edit.
  const o=objects.get(id);if(!o)return null;
  if(o.preset&&o.params!==undefined&&presets[o.preset]&&'text' in presets[o.preset].params)return {target:id,title:'title' in presets[o.preset].params,params:true};
  if(o.type==='text')return {target:id,title:false,params:false};
  for(const c of o.children||[]){const child=objects.get(c);if(child?.type==='text')return {target:c,title:false,params:false};}
  return null;
}
// Open the right editor for any object: card/text text, an edge's label, a set's title and colour.
function editObject(raw,{atEnd=false}={}){
  const o=objects.get(raw);if(!o)return false;
  if(o.type==='edge'){
    board.openEditor({at:boxOfId(raw),heading:'Edge label',caption:'Label',initial:{text:o.label||''},atEnd,
      onSubmit:v=>send({op:'set',select:raw,props:{label:v.text.trim()||null}})});
    return true;
  }
  if(o.type==='set'){
    board.openSetDialog({heading:'Edit set',title:o.title||'',color:o.color||'#7ab8ff',ok:'Save'}).then(v=>{
      if(v)send({op:'set',select:raw,props:{title:v.title,color:v.color}}).catch(()=>{});
    });
    return true;
  }
  const id=rootOf(raw),edit=editableTextOf(id)||editableTextOf(raw);if(!edit)return false;
  const target=objects.get(edit.target);
  const initial={title:'',text:target.text||''};
  if(edit.params){
    const preset=presets[target.preset]?.params||{},titleChild=objects.get(edit.target+'/title'),bodyChild=objects.get(edit.target+'/body');
    initial.title=target.overridden&&titleChild?.type==='text'?titleChild.text||'':(target.params?.title??preset.title??'');
    initial.text=target.overridden&&bodyChild?.type==='text'?bodyChild.text||'':(target.params?.text??preset.text??'');
  }
  const multiline=target.preset==='code'||target.preset==='list';
  board.openEditor({at:boxOfId(edit.target)||boxOfId(id),heading:target.preset||target.type,title:edit.title,caption:'Text',initial,atEnd,multiline,
    onSubmit:v=>{
      const params={text:v.text,...(edit.title?{title:v.title}:{})};
      let command={op:'set',select:edit.target,props:edit.params?params:{text:v.text}};
      if(edit.params&&target.overridden){
        // Keep the driver's child fixes: edit the text children, but only when every shown field has one;
        // otherwise the parameter set is refused with a toast rather than half-applied.
        const children=Object.keys(params).map(k=>[k,objects.get(`${edit.target}/${k==='text'?'body':'title'}`)]);
        if(children.every(([,c])=>c?.type==='text'))command=children.map(([k,c])=>({op:'set',select:c.id,props:{text:params[k]}}));
      }
      return send(command);
    }});
  return true;
}
board.editObject=editObject;

// ---------- global buttons and keys ----------
$('fit').onclick=fit;
$('undo').onclick=()=>send({op:'undo'}).catch(()=>{});
$('redo').onclick=()=>send({op:'redo'}).catch(()=>{});
$('physics').onclick=()=>send({op:'physics',props:{enabled:!physics.enabled}}).catch(()=>{});
$('help').onclick=()=>$('guide').hidden=!$('guide').hidden;
$('close-guide').onclick=()=>$('guide').hidden=true;
$('tool-chip').onclick=e=>{const r=e.currentTarget.getBoundingClientRect();emit('radial',r.left+r.width/2,r.bottom+110);};
$('clear-marks').onclick=()=>postMark({clear:true}).catch(()=>{});
$('send').onclick=async()=>{try{$('result').textContent=JSON.stringify(await send(JSON.parse($('command').value)));}catch(e){$('result').textContent=e.message;}};

// What a deletion removes: whatever is selected, marks included. Shift also removes a set's contents.
async function deleteSelection(withContents=false){
  const commands=[];
  const ids=[...selected].filter(id=>objects.has(id));
  if(ids.length)commands.push({op:'remove',select:ids,duration:180,...(withContents?{contents:true}:{})});
  for(const id of selectedMarks)commands.push({op:'mark',id,delete:true});
  if(!commands.length)return;
  selected.clear();selectedMarks.clear();dirty=true;emit('selection');
  await send(commands).catch(()=>{});
}
async function groupSelection(){
  const ids=[...new Set([...selected].map(id=>objects.get(id)?.type==='edge'?id:rootOf(id)))].filter(id=>objects.has(id));
  if(!ids.length){notify('Select something first, then press Ctrl-G to put it in a set.');return;}
  const v=await board.openSetDialog({heading:'Group into a set',title:'',color:board.nextSetColor(),ok:'Create set'});
  if(!v)return;
  const id=newId('set');
  await send({op:'create',object:{id,type:'set',title:v.title,color:v.color,members:ids}}).catch(()=>{});
  select([id]);
}
board.deleteSelection=deleteSelection;board.groupSelection=groupSelection;
addEventListener('keydown',e=>{
  const typing=['INPUT','TEXTAREA','SELECT'].includes(document.activeElement?.tagName);
  if(typing)return;
  const mod=e.ctrlKey||e.metaKey,key=e.key.toLowerCase();
  if(activeTool?.keydown(e))return;
  if(e.key==='Escape'){emit('escape');if(activeTool?.constructor.id!=='select')setTool('select');else clearSelection();return;}
  if((e.key==='Delete'||e.key==='Backspace')&&(selected.size||selectedMarks.size)){
    if(e.key==='Backspace'&&selected.size===1&&!selectedMarks.size&&editObject([...selected][0],{atEnd:true})){e.preventDefault();return;}
    e.preventDefault();deleteSelection(e.shiftKey);return;
  }
  if(e.code==='Space'&&!mod){e.preventDefault();$('physics').click();return;}
  if(mod&&key==='z'){e.preventDefault();send({op:e.shiftKey?'redo':'undo'}).catch(()=>{});return;}
  if(mod&&key==='y'){e.preventDefault();send({op:'redo'}).catch(()=>{});return;}
  if(mod&&key==='g'){e.preventDefault();groupSelection();return;}
  if(mod&&key==='a'){e.preventDefault();select([...objects.values()].filter(o=>isRoot(o)&&o.type!=='set').map(o=>o.id));return;}
  if(!mod&&!e.altKey&&e.key.length===1){
    for(const t of tools.values())if(t.constructor.shortcut===key){e.preventDefault();setTool(t.constructor.id);return;}
  }
});
addEventListener('resize',()=>transform());
// Tell the server at once when this tab stops being the one she is looking at.
document.addEventListener('visibilitychange',()=>ack('checkpoint',seq));
$('mode').classList.toggle('active',is3d());canvas.classList.toggle('three',is3d());
transform();
// Read-only diagnostics for local browser verification.
window.boardDiagnostics={state:()=>({seq,queue:queue.length,running,objects:Object.fromEntries(objects),physics,marks,laser,library,regions:Object.fromEntries(regions),view:viewSummary(),selected:[...selected],selectedMarks:[...selectedMarks],tool:activeTool?.constructor.id,boxes:Object.fromEntries(layout.boxes),measured:Object.fromEntries(layout.measured)}),client};

// ---------- tools and panels: discovered, not hard-coded ----------
(async()=>{
  const files=await fetch('/ui/tools.json').then(r=>r.json()).catch(()=>[]);
  for(const file of files){
    try{
      const {default:Tool}=await import('/ui/tools/'+file);
      const tool=new Tool(board);tools.set(Tool.id,tool);
    }catch(error){console.error('tool '+file+' failed to load',error);notify('tool '+file+' failed to load: '+error.message);}
  }
  const modules=await Promise.all(['dialogs','radial','minimap','settree','library'].map(n=>import('/ui/'+n+'.js')));
  for(const m of modules)m.init(board);
  setTool('select');
  emit('ready');
})();
