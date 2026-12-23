import {RegionTool,rounded,text} from '../creation.js';
import {icons} from '../icons.js';
export default class LabelTool extends RegionTool{
  static id='label';static label='Label';static shortcut='w';static order=90;
  static tooltip='Free-standing wrapped text with no box (the label preset).';static icon=icons.label;
  static defaultSize={w:260,h:0};
  static editor={caption:'Label'};
  static properties=[
    {key:'color',label:'Colour',type:'color',default:'#dde5f1'},
    {key:'size',label:'Font size',type:'number',default:18,min:8,max:200},
    {key:'align',label:'Align',type:'select',default:'left',options:['left','center','right']},
  ];
  build(r,v){
    const body=text(v,'text');if(!body.trim())return null;
    const p=this.props;
    return [{op:'create',object:{id:this.board.newId('label'),type:'label',x:rounded(r.x),y:rounded(r.y),w:Math.max(60,rounded(r.w)),text:body,color:p.color,size:+p.size,align:p.align}}];
  }
}
