import {useEffect,useState} from 'react'
import {Alert,Badge,Button,Drawer,Empty,Tag} from 'antd'
import {CloudSyncOutlined} from '@ant-design/icons'
import {commands,type AnalysisJob_Serialize as Job,type Selection_Deserialize as Params,type Changes} from './Rpc'
import {CalendarField,fmt,shanghai} from './Desktop'

export function Jobs({open,retry}:{open:(id:string)=>void,retry:(q:Params)=>void}){
 const [visible,show]=useState(false),[rows,list]=useState<Job[]>([]),[error,fail]=useState('')
 const [now,tick]=useState(Date.now())
 const running=rows.filter(r=>!r.finished_at).length
 useEffect(()=>{
  let live=true,waiting=false
  async function load(){
   if(waiting)return
   waiting=true
   try{
    const r=await commands.work('opinion_jobs')
    if(live&&typeof r==='object'&&r.opinion_jobs){fail('');list(r.opinion_jobs);tick(Date.now())}
   }catch{if(live)fail('任务状态暂不可用，正在重试。')}finally{waiting=false}
  }
  const start=()=>{show(true);void load()}
  void load()
  const timer=setInterval(load,visible||running?650:5000)
  window.addEventListener('analysis-started',start)
  return ()=>{live=false;clearInterval(timer);window.removeEventListener('analysis-started',start)}
 },[visible,running])
 const latest=rows[0]
 async function run(r:Job){
  fail('')
  try{
   if(!r.finished_at){await commands.work({cancel_job:r.job_id});return}
   show(false)
   if(r.package_id){open(r.package_id);return}
   const result=await commands.work({retry_params:r.job_id})
   if(typeof result==='object'&&result.retry_params)retry(result.retry_params)
  }catch{show(true);fail('任务状态已变化，请重新核对。')}
 }
 return <><Button className="jobs" aria-label="分析任务" onClick={()=>show(true)} icon={<Badge dot={!!latest} color={running?'blue':latest?.stage==='succeeded'?'green':'red'}><CloudSyncOutlined/></Badge>}><span className="job-copy">{running?'分析中 '+running:latest?.stage_label||'分析任务'}</span></Button>
 <Drawer open={visible} width={480} onClose={()=>show(false)} title="分析任务">
 {error&&<Alert type="warning" message={error}/>}
 {!rows.length&&<Empty description="暂无分析任务"/>}
 {rows.map(r=><div className="hit" key={r.job_id}><strong>{r.title}</strong><p><Tag color={!r.finished_at?'processing':r.package_id?'success':'warning'}>{r.stage_label}</Tag>耗时 {Math.max(0,Math.floor((Number(r.finished_at||now)-Number(r.started_at))/1000))} 秒</p>
 <small>{fmt(r.started_at)}　{r.error_message}</small>
 <Button key={r.stage} danger={!r.finished_at} onClick={()=>run(r)}>{!r.finished_at?'中止任务':r.package_id?'直达意见':'保留原参数重新预览'}</Button></div>)}</Drawer></>
}

export function Patch({value:v,onChange:change}:{value:Changes,onChange:(v:Changes)=>void}){
 const actions=v.new_actions||[],dates=v.new_deadlines||[]
 const [action,write]=useState(''),[title,label]=useState(''),[due,date]=useState('')
 return <details open={!!(actions.length||dates.length||v.category||v.requester||v.risk_level||v.counterparty)}>
 <summary>更多变更 · 逐项勾选资料、行动和硬期限</summary>
 {(['category','risk_level','counterparty','requester'] as const).map((k,i)=><div className="bar" key={k}><input type="checkbox" aria-label={'更新'+k} checked={v[k]!=null} onChange={e=>change({...v,[k]:e.target.checked?'':undefined})}/>{['类别','风险等级','相对方','业务方'][i]}
 {v[k]!=null&&<Input aria-label={'变更'+k} placeholder={k==='risk_level'?'低、中、高、重大':'新值'} value={v[k]||''} onChange={e=>change({...v,[k]:e.target.value})}/>}</div>)}
 {actions.map((a,i)=><Checkbox key={i} checked onChange={()=>change({...v,new_actions:actions.filter((_,j)=>j!==i)})}>{a}</Checkbox>)}
 <div className="bar"><Input placeholder="待添加行动" value={action} onChange={e=>write(e.target.value)}/><Button disabled={!action.trim()} onClick={()=>{change({...v,new_actions:[...actions,action]});write('')}}>勾选行动</Button></div>
 {dates.map((d,i)=><Checkbox key={i} checked onChange={()=>change({...v,new_deadlines:dates.filter((_,j)=>j!==i)})}>{d.title} · {fmt(d.due)}</Checkbox>)}
 <div className="bar"><Input placeholder="待添加期限" value={title} onChange={e=>label(e.target.value)}/><CalendarField time label="新硬期限" value={due} change={date}/><Button disabled={!due||!title.trim()} onClick={()=>{change({...v,new_deadlines:[...dates,{title,due:shanghai(due)}]});label('');date('')}}>勾选期限</Button></div></details>
}
import {Checkbox,Input} from 'antd'
