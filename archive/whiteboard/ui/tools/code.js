import {RegionTool,rounded,text} from '../creation.js';
import {icons} from '../icons.js';
export default class CodeTool extends RegionTool{
  static id='code';static label='Code';static shortcut='d';static order=60;
  static tooltip='Monospace block; whitespace is kept.';static icon=icons.code;
  static defaultSize={w:420,h:0};
  static editor={title:true,caption:'Code'};
  static properties=[
    {key:'color',label:'Outline',type:'color',default:'#8eaede'},
    {key:'fill',label:'Fill',type:'color',default:'#192435'},
    {key:'size',label:'Font size',type:'number',default:14,min:8,max:96},
  ];
  build(r,v,dragged){
    const title=text(v,'title').trim(),body=text(v,'text');
    if(!title&&!body.trim())return null;
    const id=this.board.newId('code'),p=this.props;
    const object={id,type:'code',x:rounded(r.x),y:rounded(r.y),w:Math.max(160,rounded(r.w)),color:p.color,fill:p.fill,size:+p.size};
    if(title)object.title=title;if(body)object.text=body;
    const commands=[{op:'create',object}];
    if(dragged&&r.h>40)commands.push({op:'set',select:id,props:{h:rounded(r.h)}});
    return commands;
  }
}
