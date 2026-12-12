import {useEffect,useState} from 'react'
import {Alert,Button,Dropdown,Input,Modal,Tag} from 'antd'
import {commands,type Case_Serialize as Case,type Milestone,type Work_Deserialize as Work,type ActionItem_Serialize as Action} from './bindings'

import {CalendarField,fmt,shanghai} from './Desktop'
export {fmt,shanghai}
const labels=new Map([['open','重开'],['closed','结案'],['archived','归档'],['voided','作废'],['fulfilled','已履行'],['cancelled','取消期限'],['revise','改期'],['snooze','静默提醒']])
export function Lifecycle({item,changed}:{item:Case,changed:()=>Promise<void>}){
 const [rows,set]=useState<Milestone[]>([]),[mode,show]=useState(''),[row,select]=useState<Milestone>()
 const [due,date]=useState(''),[note,reason]=useState(''),[proof,record]=useState(''),[name,title]=useState('')
 const [busy,lock]=useState(false),[error,fail]=useState('')
 async function load(after=0){
  const r=await commands.work({list_deadlines:{matter_id:item.id,after}})
  if(typeof r==='object'&&r.timeline)set(prev=>after?[...prev,...r.timeline!]:r.timeline!)
 }
 useEffect(()=>{load().catch(()=>fail('期限历史读取失败，请刷新核对。'))},[item])
 function start(op:string,m?:Milestone){show(op);select(m);reason('');record('');date('');fail('')}
 async function save(w:Work|(()=>Promise<unknown>)){
  lock(true);fail('')
  try{if(typeof w==="function")await w();else await commands.work(w);show('');date('');title('');await load();await changed()}
  catch{fail('操作未确认。请刷新核对版本、未结期限、补件及待核实交付。')}
  finally{lock(false)}
 }
 const time=mode==='revise'||mode==='snooze'
 const live=item.state==='open'
 return <div id="deadline-panel"><div className="heading"><h3>硬期限与事项状态 · 上海时间</h3>
 <div className="bar">{(live?['closed','voided']:item.state==='closed'?['archived','open']:['open']).map(k=><Button disabled={busy} key={k} onClick={()=>start(k)}>{labels.get(k)}</Button>)}</div></div>
 {error&&!mode&&<Alert type="error" message={error}/>}
 {live&&<div className="bar"><Input aria-label="期限名称" value={name} placeholder="如提交答辩" onChange={e=>title(e.target.value)}/><CalendarField time label="硬期限日期" value={mode?'':due} change={date}/><Button disabled={!due||busy} onClick={()=>save({register_deadline:{matter_id:item.id,title:name||'硬期限',due:shanghai(due)}})}>登记硬期限</Button></div>}
 {rows.filter(r=>r.active).map(m=><div className={'row'+(Number(m.due)<=Date.now()?' overdue':'')} key={m.key.id}>
 <div><b>{m.title} · {fmt(m.due)}</b><small>第 {m.key.revision} 版 · {m.kind} {m.note}</small></div>
 <Button type="primary" disabled={busy} onClick={()=>start('fulfilled',m)}>已履行</Button><Button disabled={busy} onClick={()=>start('revise',m)}>改期</Button>
 {m.kind!=='知悉'&&m.kind!=='历史知悉'&&m.kind!=='静默'&&<Button disabled={busy} onClick={()=>save(()=>commands.ackDeadline(m.key))}>已知悉</Button>}
 <Dropdown trigger={['click']} disabled={busy} menu={{items:['snooze','cancelled'].map(key=>({key,label:labels.get(key),danger:key==='cancelled'})),onClick:({key})=>start(key,m)}}><Button aria-label="更多期限操作">···</Button></Dropdown></div>)}
 <details><summary>变更历史</summary>{rows.map((m,i)=><p key={i}>{m.at!=='0'&&fmt(m.at)}　{m.title} · V{m.key.revision}　{labels.get(m.kind)||m.kind} {m.due!=='0'&&fmt(m.due)}　{m.note}　{m.kind==='静默'?fmt(m.evidence):m.evidence}</p>)}
 {rows.length>0&&rows.length%50===0&&<Button onClick={()=>load(rows.length).catch(()=>fail('读取失败'))}>更早记录</Button>}</details>
 <Modal open={!!mode} title={labels.get(mode)} onCancel={()=>show('')} okText="确认记录" confirmLoading={busy} okButtonProps={{disabled:!note.trim()||(time&&!due)}} onOk={()=>{
 if(!row)return save({case_disposition:{matter_id:item.id,version:item.version,state:mode,reason:note}})
 const key=row.key
 return save(mode==='revise'?{revise_deadline:{key,due:shanghai(due),reason:note}}:mode==='snooze'?{snooze_deadline:{key,until:shanghai(due),reason:note}}:{resolve_deadline:{key,status:mode,note,evidence:proof}})
 }}>
 {error&&<Alert type="error" message={error}/>}
 <div className="fields">{row?<Tag>{row.title} · {fmt(row.due)}</Tag>:<p>{item.title} · 结案、作废前须先处理未结硬期限、补件任务与待核实交付。</p>}
 {time&&<label>{mode==='snooze'?'静默至':'新期限'}（上海时间）<CalendarField time label="上海时间" value={due} change={date}/></label>}
 <Input.TextArea placeholder="说明或原因（必填）" value={note} onChange={e=>reason(e.target.value)}/>
 {mode==='fulfilled'&&<Input placeholder="履行凭据或回执编号" value={proof} onChange={e=>record(e.target.value)}/>}</div></Modal>
 </div>
}
export function ActionTools({a,call}:{a:Action,call:(op:string,id:string,value?:string)=>void}){
 const [mode,set]=useState(''),[value,write]=useState('')
 return <><Button onClick={()=>{set('edit');write(a.label)}}>修改</Button><Button onClick={()=>{set('plan');write(a.planned_at?new Date(Number(a.planned_at)+28800000).toISOString().slice(0,16):'')}}>计划时间</Button><Button onClick={()=>{set('cancel');write('')}}>取消行动</Button>
 <Modal open={!!mode} onCancel={()=>set('')} title={mode==='plan'?'计划时间（上海时间，可清空）':mode==='edit'?'修改行动':'取消原因'} okText="保存" okButtonProps={{disabled:mode!=='plan'&&!value.trim()}} onOk={()=>{call(mode,a.id,mode==='plan'&&value?shanghai(value):value);set('')}}>
 {mode==='plan'?<CalendarField time label="计划时间" value={value} change={write}/>:<Input value={value} onChange={e=>write(e.target.value)}/>}</Modal></>
}
