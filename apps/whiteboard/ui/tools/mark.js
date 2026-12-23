// Mark: click to drop a numbered pointer for the agent, then type an optional note. A mark sticks to the object
// under it (it follows when that object moves). Marks are movable, editable and deletable from the Select tool.
import {Tool} from '../tool.js';
import {icons} from '../icons.js';

export default class MarkTool extends Tool{
  static id='mark';static label='Mark';static shortcut='m';static zone='interaction';static order=30;
  static tooltip='Drop a numbered mark for the agent to read, with an optional note.';static icon=icons.mark;
  static actions=[{label:'Clear all marks',run:tool=>tool.board.post('/marks',{clear:true}).catch(()=>{})}];
  get cursor(){return 'tool-mark';}

  pointerdown(e,p){
    const board=this.board,hit=board.pick(e),box=hit&&board.layout.boxes.get(hit);
    const body={x:Math.round(p.x),y:Math.round(p.y)};
    if(hit&&box&&box.ox!==undefined){body.target=hit;body.offset=[Math.round(p.x-box.ox),Math.round(p.y-box.oy)];}
    board.post('/marks',body).then(r=>{
      board.setTool('select');
      board.selectMarks([r.mark.id]);
      board.editMarkNote(r.mark);
    }).catch(()=>{});
  }
}
