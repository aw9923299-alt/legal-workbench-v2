import {useEffect,useRef,useState} from 'react'
import {Alert,Button,Drawer,Empty,Input,Modal,Select,Spin,Switch,Tag,type InputRef} from 'antd'
import dayjs from 'dayjs'
import {commands,type GlobalHit,type SummaryReport} from './Rpc'
import {CalendarField,leave} from './Desktop'

const domains=['事项','案卷原件','飞书来信','知识与先例','内部意见','复核与交付']
function mark(text:string,query:string){
 if(!query)return text
 const i=text.toLowerCase().indexOf(query.toLowerCase())
 if(i<0)return text
 return <>{text.slice(0,i)}<mark>{text.slice(i,i+query.length)}</mark>{text.slice(i+query.length)}</>
}
export function Finder({jump}:{jump:(hit:GlobalHit)=>void}){
 const [visible,show]=useState(false),[query,type]=useState(''),[domain,filter]=useState(''),[offset,page]=useState(0)
 const [rows,list]=useState<GlobalHit[]>([]),[index,select]=useState(0),[busy,wait]=useState(false),[error,fail]=useState(''),[retry,again]=useState(0)
 const [source,read]=useState<{hit:GlobalHit,text:string}>()
 const input=useRef<InputRef>(null),term=query.trim()
 function reset(d='',start=0){filter(d);page(start);select(0);list([]);fail('')}
 function launch(){reset();type('');read(undefined);show(true)}
 useEffect(()=>{
  const hotkey=(e:KeyboardEvent)=>{
   if((e.metaKey||e.ctrlKey)&&e.key.toLowerCase()==='k'){e.preventDefault();launch()}
  }
  window.addEventListener('keydown',hotkey)
  return ()=>window.removeEventListener('keydown',hotkey)
 },[])
 useEffect(()=>{
  if(!visible||!term){wait(false);return}
  let live=true
  wait(true);fail('')
  const timer=setTimeout(async()=>{
   try{
    const r=await commands.work({global_search:{query:term,domain,offset}})
    if(live&&typeof r==='object'&&r.global_results)list(domains.flatMap(d=>r.global_results!.filter(x=>x.domain===d)))
   }catch{if(live)fail('未能检索，请输入较短的词语后重试。')}
   finally{if(live)wait(false)}
  },160)
  return ()=>{live=false;clearTimeout(timer)}
 },[visible,term,domain,offset,retry])
 useEffect(()=>{if(visible)document.querySelector('.search-hit.active')?.scrollIntoView({block:'nearest'})},[index,visible])
 async function choose(h:GlobalHit){
  if(!h)return
  if(h.domain==='案卷原件'||h.domain==='知识与先例'){
   try{
    const r=await commands.work({search_original:{domain:h.domain,id:h.id,ordinal:h.ordinal}})
    if(typeof r==='object'&&r.original!==undefined){read({hit:h,text:r.original});show(false)}
   }catch{fail('原文已变更或不可用，请重新检索。')}
   return
  }
  leave(()=>{show(false);jump(h)})
 }
 return <><Button className="find" aria-label="全局搜索" onClick={launch}><span className="find-copy">搜索</span>⌘K</Button>
 <Modal title="全局搜索" width={720} open={visible} onCancel={()=>show(false)} afterOpenChange={v=>{if(v)input.current?.focus()}} footer={null} destroyOnHidden>
 <div className="search-controls"><Input ref={input} placeholder="搜索事项、原文、来信或复核包" aria-label="搜索关键词" value={query} allowClear onChange={e=>{type(e.target.value);reset(domain)}} onKeyDown={e=>{
  if(!rows.length||e.nativeEvent.isComposing)return
  if(e.key==='Enter'){e.preventDefault();void choose(rows[index])}
  if(e.key==='ArrowUp'||e.key==='ArrowDown'){e.preventDefault();select((index+(e.key==='ArrowUp'?-1:1)+rows.length)%rows.length)}
 }}/>
 <Select aria-label="搜索模块" value={domain} options={['',...domains].map(value=>({label:value||'全部模块',value}))} onChange={d=>reset(d)}/></div>
 <div className="search-list">
 {error?<Alert type="warning" message={error} action={<Button onClick={()=>again(n=>n+1)}>重试</Button>}/>:busy?<Spin/>:!rows.length?<Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description={term?'暂无匹配内容':'输入关键词，用 ↑ ↓ 选择，回车打开'}/>:null}
 {domains.map(d=>{
  const group=rows.filter(h=>h.domain===d)
  if(!group.length)return null
  const total=group[0].total
  return <div key={d} className="search-group"><div className="search-heading"><b>{d} · {total}</b>
   {offset>0&&<Button size="small" type="link" onClick={()=>reset(d,offset-6)}>上一页</Button>}
   {total>offset+6&&<Button size="small" type="link" onClick={()=>reset(d,offset+6)}>更多</Button>}</div>
   {group.map(h=><button key={JSON.stringify([h.id,h.matter,h.ordinal])} className={'search-hit'+(rows[index]===h?' active':'')} onClick={()=>void choose(h)}>
   <Tag>{({accepted:'已交付',unknown:'待核实',as_is:'原样通过',edited:'修改后通过',rejected:'已驳回',needs_information:'待补件',not_sent:'未发送',queued:'排队中',sending:'发送中',cancelled:'已取消'} as Record<string,string>)[h.label]||h.label}</Tag>{mark(h.title,term)}<small>{mark(h.snippet,term)}</small></button>)}</div>
 })}
 </div></Modal>
 <Drawer title={source?.hit.title} width={660} open={!!source} onClose={()=>{read(undefined);show(true)}} extra={source?.hit.matter&&<Button onClick={()=>leave(()=>{read(undefined);jump(source.hit)})}>进入事项</Button>}>
 {source&&<><Tag>{source.hit.label}</Tag><p className="source-text">{mark(source.text,term)}</p></>}
 </Drawer></>
}
const periods=['本周','上周','近两周','本月','上月','自定义']
function dates(choice:string){
 const now=dayjs.utc().utcOffset(480)
 const monday=now.subtract((now.day()+6)%7,'day'),last=now.subtract(1,'month')
 const pairs=[[monday,now],[monday.subtract(7,'day'),monday.subtract(1,'day')],[now.subtract(13,'day'),now],[now.startOf('month'),now],[last.startOf('month'),last.endOf('month')]]
 return pairs[periods.indexOf(choice)].map(d=>d.format('YYYY-MM-DD'))
}
export function Reports(){
 const [visible,show]=useState(false),[period,pick]=useState('本周'),[[start,end],range]=useState(()=>dates('本周'))
 const [redact,mask]=useState(true),[report,set]=useState<SummaryReport>(),[busy,wait]=useState(false),[error,fail]=useState(''),[message,note]=useState('')
 function reset(){set(undefined);fail('');note('')}
 async function run(action:'preview'|'copy'|'save'){
  wait(true);fail('');note('')
  try{
   if(action==='preview'){
    const r=await commands.work({export_summary_report:{start,end,redact}})
    if(typeof r==='object'&&r.summary)set(r.summary)
   }else if(report&&action==='copy'){
    await navigator.clipboard.writeText(report.markdown);note('已复制 Markdown')
   }else if(report){
    const hash=await commands.saveDeliveryCopy(report.handle,'法务工作汇报-'+start+'-'+end+'.md')
    if(hash===report.hash)note('汇报已另存')
   }
  }catch{fail(action==='preview'?'生成失败，请核对起止日期或缩短区间后重试。':'操作未完成，请检查权限或另选保存位置。')}
  finally{wait(false)}
 }
 return <><Button onClick={()=>{reset();pick('本周');range(dates('本周'));mask(true);show(true)}}>生成汇报</Button>
 <Modal title="管理层汇报" width={780} open={visible} closable={!busy} onCancel={()=>{if(!busy)show(false)}} destroyOnHidden footer={<div className="report-tools">
 <Button disabled={!report||busy} onClick={()=>run('copy')}>复制 Markdown</Button><Button disabled={!report||busy} onClick={()=>run('save')}>另存为 .md</Button>
 <Button type="primary" loading={busy} disabled={!start||!end||start>end} onClick={()=>run('preview')}>生成预览</Button></div>}>
 <div className="report-tools">{periods.map(p=><Button disabled={busy} key={p} type={p===period?'primary':'default'} onClick={()=>{pick(p);if(p!=='自定义')range(dates(p));reset()}}>{p}</Button>)}</div>
 <fieldset className="report-tools" disabled={busy}>
 <CalendarField label="汇报开始日" value={start} change={v=>{range([v,end]);pick('自定义');reset()}}/>
 <CalendarField label="汇报结束日" value={end} change={v=>{range([start,v]);pick('自定义');reset()}}/>
 <Switch aria-label="汇报脱敏" checked={redact} onChange={v=>{mask(v);reset()}}/>脱敏</fieldset>
 {!redact&&<Alert type="warning" message="预览和文件将含事项标题、业务方及相对方，请核对分享范围。"/>}
 {error&&<Alert type="error" message={error}/>}
 {message&&<Alert type="success" message={message}/>}
 {report?<pre className="summary-preview">{report.markdown}</pre>:<p>按上海时间统计，包含首尾两日。默认隐藏事项名称及双方信息。</p>}
 </Modal></>
}
