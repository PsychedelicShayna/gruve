// Base class of the creation tools: drag a region (or click for a default size), optionally type text into the
// floating editor, commit one `create`, then fall back to the Select tool.
import {Tool} from './tool.js';

export class RegionTool extends Tool{
  static zone='creation';
  static minDrag=10;                   // below this many screen pixels a drag counts as a click
  static defaultSize={w:260,h:120};
  static editor=null;                  // {title?:bool, caption?:string, hint?:string}: ask for text before committing
  static ghostClass='ghost';
  get cursor(){return 'tool-create';}
  deactivate(){this.cancel();}
  cancel(){this.drag=null;this.ghost?.remove();this.ghost=null;this.board.closeEditor?.();}
  pointerdown(e,p){
    if(this.pending)return;
    this.drag={sx:e.clientX,sy:e.clientY,start:p,end:p};
    this.ghost=document.createElementNS('http://www.w3.org/2000/svg','rect');
    this.ghost.setAttribute('class',this.constructor.ghostClass);
    this.board.overlay.append(this.ghost);this.paint();
  }
  pointermove(e,p){if(this.drag){this.drag.end=p;this.paint();}}
  pointerup(e,p){
    if(!this.drag)return;
    const d=this.drag;d.end=p;
    const dragged=Math.hypot(e.clientX-d.sx,e.clientY-d.sy)>=this.constructor.minDrag;
    let rect=this.rect();
    if(!dragged){const s=this.constructor.defaultSize;rect={x:d.start.x,y:d.start.y,w:s.w,h:s.h};}
    this.ghost?.remove();this.drag=null;
    this.finish(rect,dragged);
  }
  pointercancel(){this.cancel();}
  keydown(e){if(e.key==='Escape'){this.cancel();this.board.setTool('select');return true;}return false;}
  rect(){
    const a=this.drag.start,b=this.drag.end;
    return {x:Math.min(a.x,b.x),y:Math.min(a.y,b.y),w:Math.abs(a.x-b.x),h:Math.abs(a.y-b.y)};
  }
  paint(){
    if(!this.ghost)return;
    const r=this.rect();
    for(const [k,v] of Object.entries({x:r.x,y:r.y,width:r.w,height:r.h,rx:6/this.board.view.z}))this.ghost.setAttribute(k,v);
  }
  finish(rect,dragged){
    const ed=this.constructor.editor;
    if(!ed){this.create(rect,{},dragged);return;}
    this.pending=true;
    this.board.openEditor({
      at:rect,heading:this.constructor.label,title:ed.title,caption:ed.caption,hint:ed.hint,initial:{},
      onSubmit:v=>{this.pending=false;this.create(rect,v,dragged);},
      onCancel:()=>{this.pending=false;this.board.setTool('select');},
    });
  }
  // Subclasses return the create-command object(s): {object, after?:[commands]} or a command array.
  build(rect,values,dragged){throw new Error('build not implemented');}
  async create(rect,values,dragged){
    const commands=this.build(rect,values,dragged);
    if(!commands)return this.board.setTool('select');
    const list=Array.isArray(commands)?commands:[commands];
    try{
      await this.board.send(list);
      const created=list.find(c=>c.op==='create');
      const id=created?.object?.id;
      this.board.setTool('select');
      if(id)this.board.select([id]);
    }catch{this.board.setTool('select');}
  }
}
// Helpers shared by the card-like tools.
export const text=(v,k)=>(v&&typeof v[k]==='string'?v[k]:'');
export const rounded=n=>Math.round(n);
