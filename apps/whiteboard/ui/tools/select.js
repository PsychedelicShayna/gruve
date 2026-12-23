// Select: the default state. Click selects, Shift/Ctrl-click toggles, left-drag on the background draws a
// selection band, left-drag on anything selected moves the whole selection (set members and group descendants
// follow), handles resize, edge ends re-attach, marks move. Middle-drag (in board.js) pans from anywhere.
import {Tool} from '../tool.js';
import {icons} from '../icons.js';
import {translate,moveTargets,bandSelect,resizeBox} from '/engine.js';
import {unproject,basis} from '/camera.js';

const NS='http://www.w3.org/2000/svg';
const el=(tag,attrs={})=>{const e=document.createElementNS(NS,tag);for(const [k,v] of Object.entries(attrs))e.setAttribute(k,v);return e;};
const round=v=>Math.round(v*100)/100;

export default class SelectTool extends Tool{
  static id='select';static label='Select';static shortcut='v';static zone='interaction';static order=10;
  static tooltip='Click, drag, band-select, resize. Middle-drag pans.';static icon=icons.select;

  activate(){this.drag=null;}
  deactivate(){this.finish(false);}
  get cursor(){return '';}

  pointerdown(e,p){
    const board=this.board,t=e.target,toggle=e.shiftKey||e.ctrlKey||e.metaKey;
    this.down={x:e.clientX,y:e.clientY,p};
    if(t.dataset?.handle){this.startResize(t.dataset.handle,t.dataset.dir,p);return;}
    if(t.dataset?.end){this.startReattach(t.dataset.edge,t.dataset.end,p);return;}
    const markEl=t.closest?.('[data-mark]');
    if(markEl){this.startMark(markEl.dataset.mark,toggle,p);return;}
    const raw=board.pick(e,{inner:e.altKey});
    if(raw&&board.objects.has(raw)){
      const wasSelected=board.selected.has(raw);
      if(toggle){board.select([raw],'toggle');this.drag={kind:'none'};return;}
      if(!wasSelected)board.select([raw]);
      this.startMove(p,wasSelected&&board.selected.size>1?raw:null);
      return;
    }
    this.startBand(p,toggle);
  }
  pointermove(e,p){
    const d=this.drag;if(!d)return;
    if(d.kind==='move')this.moveTo(e,p);
    else if(d.kind==='band')this.bandTo(p);
    else if(d.kind==='resize')this.resizeTo(p);
    else if(d.kind==='reattach')this.reattachTo(e,p);
    else if(d.kind==='mark')this.markTo(e,p);
  }
  pointerup(e,p){
    const d=this.drag;if(!d)return;
    const moved=Math.hypot(e.clientX-this.down.x,e.clientY-this.down.y)>4;
    this.drag=null;
    if(d.kind==='move')this.endMove(d,moved,e);
    else if(d.kind==='band')this.endBand(d,moved);
    else if(d.kind==='resize')this.endResize(d,moved);
    else if(d.kind==='reattach')this.endReattach(d,e,p);
    else if(d.kind==='mark')this.endMark(d,moved,e);
  }
  pointercancel(){this.finish(true);}
  finish(){
    const d=this.drag;this.drag=null;if(!d)return;
    d.band?.remove();d.line?.remove();d.ring?.remove();
    for(const id of d.locks||[]){this.board.dragging.delete(id);this.board.locked.delete(id);}
    if(d.interacting)this.board.end();
    this.board.redraw();
  }
  dblclick(e){
    const board=this.board,mark=e.target.closest?.('[data-mark]');
    if(mark){const m=board.marks.find(x=>x.id===mark.dataset.mark);if(m)board.editMarkNote(m);return;}
    const raw=board.pick(e);if(raw)board.editObject(raw);
  }

  // ---- move ----
  startMove(p,collapseTo){
    const board=this.board,{objs,sets}=moveTargets([...board.selected],board.objects);
    const locks=[...objs];
    for(const id of objs){
      const o=board.objects.get(id);board.locked.add(id);board.dragging.add(id);
      o.vx=0;o.vy=0;                      // a drag starts from rest, so Motion cannot fling it on release
    }
    board.begin();
    this.drag={kind:'move',objs,sets,locks,last:p,start:p,collapseTo,interacting:true,
      start3d:board.is3d(),orig:new Map(objs.map(id=>{const o=board.objects.get(id);return [id,{x:o.x||0,y:o.y||0,z:o.z||0}];})),
      origSets:new Map(sets.map(id=>{const o=board.objects.get(id);return [id,{x:o.x,y:o.y}];}))};
  }
  moveTo(e,p){
    const board=this.board,d=this.drag;
    if(!d.objs.length&&!d.sets.length)return;
    let dx=p.x-d.last.x,dy=p.y-d.last.y,dz=0;
    if(board.is3d()){
      // 3D drags on the camera-facing plane through the first object, so no angle is ever grazing.
      const root=board.objects.get(d.objs[0]);if(!root)return;
      const C=board.cam(),anchor={x:root.x||0,y:root.y||0,z:root.z||0},normal=basis(board.view.yaw,board.view.pitch).forward;
      const last=d.lastScreen||{x:this.down.x,y:this.down.y};
      const a=unproject(last.x,last.y,C,anchor,normal),b=unproject(e.clientX,e.clientY,C,anchor,normal);
      d.lastScreen={x:e.clientX,y:e.clientY};
      if(!a||!b)return;
      dx=b.x-a.x;dy=b.y-a.y;dz=b.z-a.z;d.threeD=true;
    }else d.last=p;
    if(!dx&&!dy&&!dz)return;
    for(const id of d.objs){translate(id,dx,dy,board.objects,board.layout.boxes);if(dz){const o=board.objects.get(id);o.z=(o.z||0)+dz;}}
    for(const id of d.sets){const s=board.objects.get(id);s.x+=dx;s.y+=dy;}
    board.redraw();
  }
  async endMove(d,moved,e){
    const board=this.board;
    const release=()=>{for(const id of d.locks){board.dragging.delete(id);board.locked.delete(id);}board.end();};
    if(!moved){
      release();
      // A plain click on one member of a multi-selection narrows to it.
      if(d.collapseTo)board.select([d.collapseTo]);
      return;
    }
    const to={};
    for(const id of d.objs){const o=board.objects.get(id);to[id]=d.threeD?[round(o.x||0),round(o.y||0),round(o.z||0)]:[round(o.x||0),round(o.y||0)];}
    for(const id of d.sets){const o=board.objects.get(id);to[id]=[round(o.x),round(o.y)];}
    try{const r=await board.send({op:'move',to});await board.applied(r.last);}
    catch{
      for(const [id,v] of d.orig){const o=board.objects.get(id);if(o){o.x=v.x;o.y=v.y;if(d.threeD)o.z=v.z;}}
      for(const [id,v] of d.origSets){const o=board.objects.get(id);if(o){o.x=v.x;o.y=v.y;}}
    }
    release();board.redraw();
  }

  // ---- band ----
  startBand(p,toggle){
    const band=el('rect',{class:'band'});this.board.overlay.append(band);
    this.drag={kind:'band',start:p,band,toggle,rect:{x:p.x,y:p.y,w:0,h:0}};
    this.bandTo(p);
  }
  bandTo(p){
    const d=this.drag,x=Math.min(d.start.x,p.x),y=Math.min(d.start.y,p.y),w=Math.abs(p.x-d.start.x),h=Math.abs(p.y-d.start.y);
    d.rect={x,y,w,h};
    for(const [k,v] of Object.entries({x,y,width:w,height:h}))d.band.setAttribute(k,v);
  }
  endBand(d,moved){
    const board=this.board;d.band.remove();
    if(!moved){if(!d.toggle)board.clearSelection();return;}
    const boxes=new Map(board.layout.boxes);
    for(const [id,r] of board.regions)boxes.set(id,{x:r.x,y:r.y,w:r.w,h:r.h});
    const hits=bandSelect(d.rect,board.objects,boxes,o=>board.boxOfId(o.id));
    const marks=board.marks.filter(m=>{const q=board.markPosition(m);return q.x>=d.rect.x&&q.x<=d.rect.x+d.rect.w&&q.y>=d.rect.y&&q.y<=d.rect.y+d.rect.h;}).map(m=>m.id);
    board.select(hits,d.toggle?'add':'replace');
    board.selectMarks(marks,'add');
  }

  // ---- resize ----
  startResize(id,dir,p){
    const board=this.board,o=board.objects.get(id),b=board.boxOfId(id);if(!o||!b)return;
    board.begin();board.locked.add(id);board.dragging.add(id);
    this.drag={kind:'resize',id,dir,start:p,box:{...b},hadRadius:Object.hasOwn(o,'r'),locks:[id],interacting:true,
      orig:{x:o.x,y:o.y,w:o.w,h:o.h,r:o.r},hadFree:['x','y','w','h'].every(k=>typeof o[k]==='number')};
  }
  resizeTo(p){
    const board=this.board,d=this.drag,o=board.objects.get(d.id);if(!o)return;
    const n=resizeBox(d.dir,d.box,p.x-d.start.x,p.y-d.start.y);
    o.x=Math.round(n.x);o.y=Math.round(n.y);o.w=Math.round(n.w);o.h=Math.round(n.h);
    if(o.type==='ellipse'&&o.r!==undefined)delete o.r;
    d.moved=true;board.redraw();
  }
  async endResize(d,moved){
    const board=this.board,o=board.objects.get(d.id);
    const release=()=>{board.dragging.delete(d.id);board.locked.delete(d.id);board.end();};
    if(!d.moved||!o){release();return;}
    const props={};
    for(const k of ['x','y','w','h'])if(o[k]!==d.orig[k])props[k]=o[k];
    if(d.hadRadius)props.r=null;
    try{const r=await board.send({op:'set',select:d.id,props});await board.applied(r.last);}
    catch{for(const k of ['x','y','w','h','r'])if(d.orig[k]===undefined)delete o[k];else o[k]=d.orig[k];}
    release();board.redraw();
  }

  // ---- edge ends ----
  startReattach(edgeId,end,p){
    const board=this.board,line=el('line',{class:'connector-line'});board.overlay.append(line);
    const edgeEl=board.canvas.querySelector(`[data-id="${CSS.escape(edgeId)}"]`);
    if(edgeEl)edgeEl.style.pointerEvents='none';
    this.drag={kind:'reattach',edge:edgeId,end,line,start:p,edgeEl};
    this.reattachTo(null,p);
  }
  reattachTo(e,p){
    const board=this.board,d=this.drag,edge=board.objects.get(d.edge);if(!edge)return;
    const other=d.end==='from'?'to':'from';
    const anchor=edge[other],id=typeof anchor==='string'?anchor:anchor?.id;
    let ox,oy;
    if(id&&board.layout.boxes.get(id)){const b=board.layout.boxes.get(id);ox=b.x+b.w/2;oy=b.y+b.h/2;}
    else if(Array.isArray(anchor)){ox=anchor[0];oy=anchor[1];}else{ox=p.x;oy=p.y;}
    for(const [k,v] of Object.entries({x1:ox,y1:oy,x2:p.x,y2:p.y}))d.line.setAttribute(k,v);
    d.hot?.remove();d.hot=null;
    if(e){
      const hit=document.elementFromPoint(e.clientX,e.clientY)?.closest?.('[data-id]'),target=hit&&board.rootOf(hit.dataset.id);
      if(target&&target!==d.edge&&board.objects.get(target)?.type!=='edge'){
        const b=board.boxOfId(target);
        if(b){d.hot=el('rect',{class:'connector-hot',x:b.x-4,y:b.y-4,width:b.w+8,height:b.h+8,rx:8});board.overlay.append(d.hot);}
      }
    }
  }
  async endReattach(d,e,p){
    const board=this.board;d.line.remove();d.hot?.remove();if(d.edgeEl)d.edgeEl.style.pointerEvents='';
    const hit=document.elementFromPoint(e.clientX,e.clientY)?.closest?.('[data-id]'),target=hit&&board.rootOf(hit.dataset.id);
    const other=d.end==='from'?'to':'from',edge=board.objects.get(d.edge);if(!edge)return;
    const otherId=typeof edge[other]==='string'?edge[other]:edge[other]?.id;
    const anchor=target&&target!==d.edge&&board.objects.get(target)?.type!=='edge'&&board.objects.get(target)?.type!=='set'?target:[round(p.x),round(p.y)];
    if(anchor===otherId&&typeof anchor==='string'){board.notify('An edge needs two different ends.');return;}
    await board.send({op:'set',select:d.edge,props:{[d.end]:anchor}}).catch(()=>{});
  }

  // ---- marks ----
  startMark(id,toggle,p){
    const board=this.board,m=board.marks.find(x=>x.id===id);if(!m)return;
    if(toggle){board.selectMarks([id],'toggle');this.drag={kind:'none'};return;}
    if(!board.selectedMarks.has(id)||board.selected.size)board.selectMarks([id]);
    const q=board.markPosition(m);
    this.drag={kind:'mark',id,start:p,orig:{x:m.x,y:m.y,target:m.target,offset:m.offset},base:q};
    board.begin();this.drag.interacting=true;
  }
  markTo(e,p){
    const board=this.board,d=this.drag,m=board.marks.find(x=>x.id===d.id);if(!m)return;
    m.x=d.base.x+p.x-d.start.x;m.y=d.base.y+p.y-d.start.y;m.target=null;m.offset=null;
    d.moved=true;board.redraw();
    this.board.emit('marks');
  }
  async endMark(d,moved,e){
    const board=this.board,m=board.marks.find(x=>x.id===d.id);board.end();
    if(!moved||!m)return;
    const hit=document.elementFromPoint(e.clientX,e.clientY)?.closest?.('[data-id]'),raw=hit?.dataset.id,target=raw?board.rootOf(raw):null;
    const root=target&&board.layout.boxes.get(target);
    const body={id:m.id,x:round(m.x),y:round(m.y),target:target||null,...(root&&root.ox!==undefined?{offset:[round(m.x-root.ox),round(m.y-root.oy)]}:{})};
    try{await board.post('/marks',{move:body});}
    catch{Object.assign(m,d.orig);board.redraw();}
  }
}
