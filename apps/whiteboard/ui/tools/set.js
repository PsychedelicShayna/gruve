import {RegionTool,rounded} from '../creation.js';
import {icons} from '../icons.js';
import {bandSelect} from '/engine.js';
export default class SetTool extends RegionTool{
  static id='set';static label='Set';static shortcut='s';static order=50;
  static tooltip='Drag an empty region into existence as a titled, coloured set. (Ctrl-G makes one from a selection.)';static icon=icons.set;
  static ghostClass='ghost set';
  static defaultSize={w:420,h:300};
  static properties=[
    {key:'capture',label:'Take objects inside',type:'bool',default:false},
  ];
  finish(rect){
    this.pending=true;
    this.board.openSetDialog({heading:'New set',title:'',color:this.board.nextSetColor(),ok:'Create'}).then(v=>{
      this.pending=false;
      if(!v){this.board.setTool('select');return;}
      this.create(rect,v);
    });
  }
  build(r,v){
    const board=this.board,id=board.newId('set');
    const object={id,type:'set',title:v.title,color:v.color,x:rounded(r.x),y:rounded(r.y),w:Math.max(40,rounded(r.w)),h:Math.max(40,rounded(r.h)),members:[]};
    if(this.props.capture){
      const band={x:r.x,y:r.y,w:r.w,h:r.h};
      const inside=bandSelect(band,board.objects,board.layout.boxes,o=>board.edgeBox(o)).filter(i=>board.objects.get(i)?.type!=='set');
      object.members=inside;
    }
    return [{op:'create',object}];
  }
}
