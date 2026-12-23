import {RegionTool,rounded} from '../creation.js';
import {icons} from '../icons.js';
export default class RectTool extends RegionTool{
  static id='rect';static label='Rectangle';static shortcut='r';static order=30;
  static tooltip='Rectangle primitive; drag its size.';static icon=icons.rect;
  static defaultSize={w:200,h:120};
  static properties=[
    {key:'color',label:'Stroke',type:'color',default:'#8eaede'},
    {key:'fill',label:'Fill',type:'color',default:'#192435'},
    {key:'strokeWidth',label:'Stroke width',type:'number',default:2,min:.5,max:20,step:.5},
    {key:'rx',label:'Corner radius',type:'number',default:6,min:0,max:200},
  ];
  build(r){
    const p=this.props;
    return [{op:'create',object:{id:this.board.newId('rect'),type:'rect',x:rounded(r.x),y:rounded(r.y),w:Math.max(8,rounded(r.w)),h:Math.max(8,rounded(r.h)),color:p.color,fill:p.fill,strokeWidth:+p.strokeWidth,rx:+p.rx}}];
  }
}
