// Laser pointer: hold the left button and a dot with a fading trail follows the pointer on every connected view
// and is readable by the agent (GET /laser). Releasing leaves the dot where it was, until it is moved again or
// cleared. Nothing on the board is selected, moved or hit-tested while this tool is active.
import {Tool} from '../tool.js';
import {icons} from '../icons.js';

const INTERVAL=33;

export default class LaserTool extends Tool{
  static id='laser';static label='Laser';static shortcut='l';static zone='interaction';static order=20;
  static tooltip='Hold to point; the dot stays where you let go and the agent can read it.';static icon=icons.laser;
  static properties=[{key:'color',label:'Colour',type:'color',default:'#40e0d0'}];
  static actions=[{label:'Clear dot',run:tool=>tool.clear()}];
  get cursor(){return 'tool-laser';}

  activate(){this.board.localLaser=true;}
  deactivate(){if(this.held)this.release(this.last);this.board.localLaser=false;}
  pointerdown(e,p){
    this.held=true;this.trail=[];this.last=p;this.sent=0;
    this.push(p,true);
  }
  pointermove(e,p){if(this.held){this.last=p;this.push(p,true);}}
  pointerup(e,p){this.release(p);}
  pointercancel(){this.release(this.last);}
  release(p){
    if(!this.held)return;
    this.held=false;clearTimeout(this.timer);this.timer=null;
    const at=p||this.last;
    this.show(at,false);
    this.post({x:at.x,y:at.y,held:false});
  }
  keydown(e){return false;}

  // Show locally at once (no round trip), tell the server at most every INTERVAL ms, always sending the newest point.
  show(p,held){
    const t=Date.now();
    this.trail=[...(this.trail||[]),[p.x,p.y,t]].slice(-48);
    this.board.setLaser({visible:true,held,x:p.x,y:p.y,color:this.props.color,trail:held?this.trail:[],at:t,by:this.board.client});
  }
  push(p,held){
    this.show(p,held);
    const now=performance.now();
    if(now-this.sent>=INTERVAL){this.sent=now;this.post({x:p.x,y:p.y,held});}
    else if(!this.timer)this.timer=setTimeout(()=>{this.timer=null;if(this.held){this.sent=performance.now();this.post({x:this.last.x,y:this.last.y,held:true});}},INTERVAL);
  }
  post(body){
    // Posts are chained so the final release can never be overtaken by an older held position.
    this.chain=(this.chain||Promise.resolve()).then(()=>fetch('/laser',{method:'POST',headers:{'Content-Type':'application/json'},
      body:JSON.stringify({...body,color:this.props.color,client:this.board.client})})).catch(()=>{});
  }
  clear(){
    this.board.setLaser({visible:false,held:false,trail:[]});
    this.chain=(this.chain||Promise.resolve()).then(()=>fetch('/laser',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({clear:true})})).catch(()=>{});
  }
  propsChanged(key,value){
    const l=this.board.laser;
    if(key==='color'&&l?.visible){this.board.setLaser({...l,color:value});this.post({x:l.x,y:l.y,held:false});}
  }
}
