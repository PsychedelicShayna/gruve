// Connector: drag from one object to another to draw an arrow between them. The edge is a real edge object, so it
// keeps following both ends and can be relabelled, re-attached or deleted from the Select tool.
import {Tool} from '../tool.js';
import {icons} from '../icons.js';

const NS='http://www.w3.org/2000/svg';

export default class ConnectorTool extends Tool{
  static id='connector';static label='Connector';static shortcut='e';static zone='creation';static order=70;
  static tooltip='Drag from one object to another to connect them with an arrow.';static icon=icons.connector;
  static properties=[
    {key:'head',label:'Arrow head',type:'select',options:['arrow','open','none','dot','diamond','bar'],default:'arrow'},
    {key:'route',label:'Route',type:'select',options:['straight','curve','elbow'],default:'straight'},
    {key:'dash',label:'Dashed',type:'bool',default:false},
    {key:'color',label:'Colour',type:'color',default:'#8eaede'},
  ];
  get cursor(){return 'tool-connector';}
  deactivate(){this.cancel();}
  cancel(){this.drag=null;this.line?.remove();this.hot?.remove();this.line=this.hot=null;}
  target(e){
    const hit=document.elementFromPoint(e.clientX,e.clientY)?.closest?.('[data-id]');
    const id=hit&&this.board.rootOf(hit.dataset.id),o=id&&this.board.objects.get(id);
    return o&&o.type!=='edge'&&o.type!=='set'?id:null;
  }
  pointerdown(e,p){
    const from=this.target(e);
    if(!from){this.board.notify('Start the connector on an object.');return;}
    this.drag={from,start:p};
    this.line=document.createElementNS(NS,'line');this.line.setAttribute('class','connector-line');this.board.overlay.append(this.line);
    this.pointermove(e,p);
  }
  pointermove(e,p){
    if(!this.drag)return;
    const b=this.board.layout.boxes.get(this.drag.from);
    const ax=b?b.x+b.w/2:p.x,ay=b?b.y+b.h/2:p.y;
    for(const [k,v] of Object.entries({x1:ax,y1:ay,x2:p.x,y2:p.y}))this.line.setAttribute(k,v);
    this.hot?.remove();this.hot=null;
    const t=this.target(e);
    if(t&&t!==this.drag.from){const q=this.board.boxOfId(t);
      if(q){this.hot=document.createElementNS(NS,'rect');for(const [k,v] of Object.entries({class:'connector-hot',x:q.x-4,y:q.y-4,width:q.w+8,height:q.h+8,rx:8}))this.hot.setAttribute(k,v);this.board.overlay.append(this.hot);}}
  }
  async pointerup(e,p){
    const d=this.drag;if(!d)return;
    const to=this.target(e);this.cancel();
    if(!to||to===d.from){this.board.notify('Drop the connector on a different object.');return;}
    const id=this.board.newId('edge'),pr=this.props;
    const edge={id,type:'edge',from:d.from,to,head:pr.head==='none'?undefined:pr.head,route:pr.route,color:pr.color,...(pr.dash?{dash:[6,5]}:{})};
    for(const k of Object.keys(edge))if(edge[k]===undefined)delete edge[k];
    try{await this.board.send({op:'create',object:edge});this.board.setTool('select');this.board.select([id]);}catch{}
  }
  pointercancel(){this.cancel();}
  keydown(e){if(e.key==='Escape'){this.cancel();this.board.setTool('select');return true;}return false;}
}
