import {useEffect,useState,type ReactNode} from 'react'
import {Alert,Button,Checkbox,Input,Select,Tag} from 'antd'
import {commands,type CaseFilter,type Case_Serialize as Case,type Register,type Card_Serialize as Card} from './Rpc'
import {Reports} from './Global'
import {Empty} from 'antd'
import {CalendarField} from './Desktop'
import {fmt} from './Lifecycle'

export const emptyFilter:CaseFilter={query:'',state:'',risk:'',category:'',start:'',end:''}
const states=new Map([['','全部状态'],['open','办理中'],['closed','已结案'],['archived','已归档'],['voided','已作废']])
export function CaseBrowser({open,visible,fallback}:{open:(id:string)=>void,visible:boolean,fallback:Case[]}){
 const [form,set]=useState(emptyFilter),[filter,apply]=useState(emptyFilter)
 const [stack,page]=useState(['']),[next,more]=useState(''),[rows,list]=useState<Case[]>(fallback)
 const [busy,lock]=useState(false),[error,fail]=useState(''),[summary,report]=useState<Register>(),[redact,mask]=useState(true)
 const [saved,remember]=useState('')
 useEffect(()=>{
  if(!visible)return
  let live=true
  lock(true);fail('')
  commands.work({list_cases:{filter,cursor:stack.at(-1)||''}}).then(r=>{if(live&&typeof r==='object'&&r.cases){list(r.cases.items);more(r.cases.next)}}).catch(()=>{if(live)fail('暂时无法读取案卷。请检查受理日期范围后重新检索。')}).finally(()=>{if(live)lock(false)})
  return ()=>{live=false}
 },[filter,stack,visible,fallback])
 function search(){report(undefined);apply(form);page([''])}
 async function download(format:string){
  lock(true);fail('');remember('')
  try{
   const r=await commands.work({export_register:{filter,format,redact}})
   if(typeof r==='object'&&r.register){
    report(r.register)
    const hash=await commands.saveDeliveryCopy(r.register.handle,'法务受理台账-'+(filter.end||'全部')+'.'+format)
    if(hash===r.register.hash)remember(r.register.handle)
   }
  }catch{fail('导出未确认。检查日期和目标位置，请勿覆盖已有文件。')}finally{lock(false)}
 }
 return <section hidden={!visible}><h2>全部事项</h2>
 <div className="bar">
 <Input placeholder="标题、相对方、业务方或原件名" aria-label="案卷检索" value={form.query} onChange={e=>set({...form,query:e.target.value})} onPressEnter={search}/>
 <Input placeholder="类别" aria-label="筛选类别" value={form.category} onChange={e=>set({...form,category:e.target.value})}/>
 <Select aria-label="筛选风险" options={['','低','中','高','重大'].map(value=>({value,label:value||'全部风险'}))} value={form.risk} onChange={risk=>set({...form,risk})}/>
 <Select aria-label="筛选状态" options={Array.from(states,([value,label])=>({value,label}))} value={form.state} onChange={state=>set({...form,state})}/>
 </div>
 <div className="bar"><span>受理日期（上海）</span>
 <CalendarField label="受理起日" value={form.start} change={start=>set({...form,start})}/>
 <CalendarField label="受理止日" value={form.end} change={end=>set({...form,end})}/>
 <Button type="primary" disabled={busy} onClick={search}>检索案卷</Button>
 <Button onClick={()=>{set(emptyFilter);apply(emptyFilter);page(['']);report(undefined)}}>重置</Button></div>
 <div className="bar">
 <Checkbox checked={redact} onChange={e=>mask(e.target.checked)}>脱敏</Checkbox>
 <Reports/>{['csv','md'].map(f=><Button key={f} disabled={busy||form!==filter||!!error&&rows.length===0} onClick={()=>download(f)}>导出 {f==='csv'?'CSV':'Markdown'}</Button>)}
 <small>{form!==filter?'请先检索，再导出全部匹配记录。':'按更新时间倒序 · 台账包含所有匹配页'}</small></div>
 {error&&<Alert type="error" message={error}/>}
 {summary&&<div className="hit">受理 {summary.total} 件 · 合同 {summary.series} 系列 · 成功审查 {summary.rounds} 轮 · 有据响应 {summary.responded} 件 · 未响应 {summary.unanswered} 件 · 待核实 {summary.unknown} 件
 <small>合同类按系列去重，审查轮次按成功的合同审查运行计。仅统计有回执的对外响应。</small>
 {saved===summary.handle?<Button onClick={()=>commands.revealCopy(saved).catch(()=>fail('请在已选位置查看文件。'))}>在 Finder 中显示</Button>:<small>台账已生成，尚未确认另存。</small>}</div>}
 {!rows.length&&!busy&&<p className="time">暂无事项。点击上方「新建事项」或调整筛选。</p>}
 {rows.map(c=><button className="line" key={c.id} onClick={()=>open(c.id)}><div><b>{c.title}</b>
 <small>{[c.info.counterparty,c.info.requester,c.info.category,c.info.risk_level].filter(Boolean).join(' · ')}</small><small>{[c.progress||'待跟进',c.next||'待定下一步'].map(s=>s.length>80?s.slice(0,80)+'…':s).join(' · ')}</small>
 </div><Tag>{states.get(c.state)}</Tag>{c.due&&"硬期 "+fmt(c.due)}</button>)}
 <div className="bar"><Button disabled={busy||stack.length===1} onClick={()=>page(stack.slice(0,-1))}>上一页事项</Button>第 {stack.length} 页<Button disabled={busy||!next} onClick={()=>page([...stack,next])}>下一页事项</Button></div></section>
}
export function Reviews({matter='',bucket='',fallback,render,empty}:{matter?:string,bucket?:string,fallback:Card[],render:(items:Card[])=>ReactNode,empty:string}){
 const [rows,list]=useState<Card[]>(),[next,more]=useState(''),[error,fail]=useState(false),[pages,set]=useState([''])
 useEffect(()=>{
  let live=true
  commands.work({list_reviews:{matter_id:matter,bucket,cursor:pages.at(-1)||''}}).then(r=>{if(live&&typeof r==='object'&&r.reviews){fail(false);list(r.reviews.items);more(r.reviews.next)}}).catch(()=>{if(live)fail(true)})
  return ()=>{live=false}
 },[matter,bucket,pages,fallback])
 const items=rows??fallback
 return <>{error&&<Alert type="error" message="复核列表更新失败，请刷新核对。"/>}{render(items)}{!items.length&&<Empty className="review-empty" image={Empty.PRESENTED_IMAGE_SIMPLE} description={empty+"，可切换上方分组查看其他记录。"}/>}
 {pages.length>1&&<Button onClick={()=>set(pages.slice(0,-1))}>上一页复核</Button>}{next&&<Button onClick={()=>set([...pages,next])}>下一页复核</Button>}</>
}
