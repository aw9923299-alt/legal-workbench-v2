import {Jobs,Patch} from './Jobs'
import type {Selection_Deserialize as Params} from './Rpc'
import {Finder} from './Global'
import {CalendarField,leave,useDirty,fatal} from './Desktop'
import {useEffect,useRef,useState,type ReactNode} from 'react'
import {Alert,Button,Checkbox,Drawer,Input,Modal,Select,Tag} from 'antd'
import {CalendarOutlined,InboxOutlined,FolderOpenOutlined,AuditOutlined,ReadOutlined,SettingOutlined,MenuOutlined,RightOutlined,ReloadOutlined} from '@ant-design/icons'
import {commands,type Fault as ApiFault,type Desk_Serialize as Desk,type Work_Deserialize as Work,type Letter_Serialize as Letter,type Packet_Serialize as Packet,type Card_Serialize as Card,type Proposal,type Case_Serialize as Case,type Dossier_Serialize as Dossier,type PageImage,type Excerpt_Serialize as Excerpt,type SourceRef,type Changes} from './Rpc'
import type {ManualTarget,DeliveryCopy,CaseExport_Serialize as CaseExport,FilePick} from './Rpc'
import {Files,CaseEditor,caseLabel} from './Cases'
import {Preservation,Redline} from './Preservation'
import {CaseBrowser,Reviews,emptyFilter} from './Register'
import {Personal,Deadlines} from './Local'
import {Workspace,EvidenceDrawer,pageFor,Product} from './Workspace'

const entries=['今日','收件','事项','复核与交付','知识与先例']
const icons=[CalendarOutlined,InboxOutlined,FolderOpenOutlined,AuditOutlined,ReadOutlined]
const buckets=['待审意见','待审外发','补件与驳回','交付待核实','已交付台账','已审内稿']
const filters=new Map([['','全部'],['pending','待判断'],['supplement','补充材料'],['processed','已处理'],['ignored','已忽略'],['attention','需介入']])
const states=new Map([['unknown','待核实'],['accepted','已交付'],['queued','待回填'],['sending','交付中'],['not_sent','未送出'],['rejected','已驳回'],['needs_information','待补件'],['as_is','原样批准'],['edited','修改后批准']])
const empty={progress:'',next:''}
const same=(a:SourceRef,b:SourceRef)=>a.scope===b.scope&&a.message===b.message&&a.revision===b.revision
import {fmt,shanghai,Lifecycle,ActionTools} from './Lifecycle'
const channels=new Map([['wechat','微信'],['email','邮件'],['offline_handoff','线下交付']])
function Diff({before,after}:{before:string,after:string}){
 const a=before.split('\n'),b=after.split('\n'),out:ReactNode[]=[]
 const bounded=a.length*b.length<=250000
 const l=bounded?Array.from({length:a.length+1},()=>new Uint32Array(b.length+1)):[]
 if(bounded)for(let i=a.length-1;i>=0;i--)for(let j=b.length-1;j>=0;j--)l[i][j]=a[i]===b[j]?l[i+1][j+1]+1:Math.max(l[i+1][j],l[i][j+1])
 let i=0,j=0
 while(i<a.length||j<b.length){
  if(a[i]===b[j]){out.push(<div key={out.length}>{a[i++]}</div>);j++}
  else if(i<a.length&&(j===b.length||!bounded||l[i+1][j]>=l[i][j+1]))out.push(<del style={{display:"block",background:"#ffebe9"}} key={out.length}>− {a[i++]}</del>)
  else out.push(<ins style={{display:"block",background:"#dcfce7"}} key={out.length}>+ {b[j++]}</ins>)
 }
 return <div className="hit"><b>原稿（−）与定稿（+）</b>{out}</div>
}
const targetName=(t:Letter['target'])=>t.target_type==='manual'?[channels.get(t.kind),t.name,t.conversation].filter(Boolean).join(' · '):t.name+' · '+(t.kind==='p2p'?'单聊':'群聊')+' · 尾号 '+t.tail
const bucket=(c:Card)=>c.state==='unknown'?3:c.state==='accepted'?4:c.state==='not_sent'||['needs_information','rejected'].includes(c.decision)?2:c.internal?0:1
async function work(w:Work){
 const r=await commands.work(w)
 if(typeof r==='string')return {id:''}
 return r
}
function Fields({value,onChange}:{value:Changes,onChange:(c:Changes)=>void}){
 return <><label>进展<Input aria-label="进展" value={value.progress} onChange={e=>onChange({...value,progress:e.target.value})}/></label>
 <label>下一步<Input aria-label="下一步" value={value.next} onChange={e=>onChange({...value,next:e.target.value})}/></label><Patch value={value} onChange={onChange}/></>
}
function Queue({title,children,none}:{title:string,children:ReactNode,none:boolean}){
 return <section><h2>{title}</h2>{none?<p className="time">暂无{title}</p>:children}</section>
}
export function Workbench({status,live,messages,disconnect,invalid}:{invalid:string|null,status:ReactNode,live:boolean,messages:Record<Fault,string>,disconnect:(f:Fault)=>void}){
 const [importing,importData]=useState(false)
 const [resume,restore]=useState<Params>()
 const inboxRequest=useRef(0)
 const [nav,setNav]=useState(0),[menu,setMenu]=useState(false),[settings,setSettings]=useState(false)
 const [alarm,warn]=useState(invalid)
 const [attention,showAttention]=useState(false)
 async function findLinked(title:string){
  let cursor='',match=''
  do{
   const batch=(await work({list_cases:{filter:{...emptyFilter,state:'open',query:title},cursor}})).cases
   if(!batch)break
   for(const c of batch.items){
    if(c.title!==title)continue
    if(match)throw 'conflict'
    match=c.id
   }
   cursor=batch.next
  }while(cursor)
  if(!match)throw 'conflict'
  return match
 }
 const [matchesCases,suggest]=useState<Case[]>([])
 const [letterPages,paging]=useState(['']),[later,nextPage]=useState('')
 const lastCase=useRef(''),loadSeq=useRef(0),searchSeq=useRef(0)
 const [desk,setDesk]=useState<Desk>({cases:[],proposals:[],reviews:[],api:false,inbox_counts:[],review_counts:[]})
 const [letter,setLetter]=useState<Letter>(),[letters,setLetters]=useState<Letter[]>([]),[filter,setFilter]=useState('pending'),[cursor,setCursor]=useState('')
 const [picks,pickFiles]=useState<FilePick[]>([])
 const [current,pick]=useState(''),[data,setData]=useState<Dossier>(),[selected,setSelected]=useState<SourceRef[]>([])
 const [additional,append]=useState<Proposal[]>([]),[moreProposals,proceed]=useState('')
 const [caseProposals,propose]=useState<Proposal[]>([]),[related,updateRelated]=useState<Case>()
 const [proposal,setProposal]=useState<Proposal>(),[changes,modify]=useState<Changes>(empty),[conflict,setConflict]=useState(false)
 const [ packet,setPacket]=useState<Packet>(),[tab,setTab]=useState(0),[deep,setDeep]=useState('')
 const [local,manual]=useState<ManualTarget>(),[exports,exportList]=useState<CaseExport[]>([]),[copy,bindCopy]=useState<DeliveryCopy>()
 const [composing,compose]=useState(false),[parent,setParent]=useState<string>(),[previous,setPrevious]=useState<string>(),[recipient,target]=useState<Letter['target']>(),[reply,setReply]=useState('')

 const [linkTitle,linkTo]=useState('')
 const [title,name]=useState(''),[file,setFile]=useState(''),[action,label]=useState('')
 const [editing,edit]=useState(false),[body,write]=useState(''),[reason,note]=useState(''),[checked,check]=useState(false),[sentAt,setSentAt]=useState(''),[matches,hits]=useState<string[]>()
 const [busy,pending]=useState(0),[error,fail]=useState(''),[excerpt,setExcerpt]=useState<Excerpt>(),[page,setPage]=useState<PageImage|null>()
 const composingDirty=composing&&!!(reply||local?.name||local?.description||copy||recipient)
 const reviewDirty=!!packet&&!!((editing&&body!==packet.original)||reason||sentAt)
 useDirty(composingDirty||reviewDirty)
 const active=current?(data?.item?.id===current?data.item:desk.cases.find(m=>m.id===current)):undefined
 const choices=[...desk.cases,...matchesCases.filter(m=>!desk.cases.some(x=>x.id===m.id))]
 async function lookupCases(query:string){
  const token=++searchSeq.current
  const matches=(await work({list_cases:{filter:{...emptyFilter,state:'open',query},cursor:''}})).cases
  if(token===searchSeq.current)suggest(matches?.items||[])
 }
 const p=packet?.card
 const locked=busy>0
 const activeProposal=related?.id===proposal?.matter?related:desk.cases.find(m=>m.id===proposal?.matter)
 async function relatedCase(id:string){
  const d=(await work({case:id})).case?.item
  if(d)updateRelated(d)
 }
 async function loadProposals(id:string,cursor=''){
  const batch=(await work({list_proposals:{matter_id:id,cursor}})).proposals
  if(batch){
   if(id)propose(old=>cursor?[...old,...batch.items]:batch.items)
   else append(old=>cursor?[...old,...batch.items]:[])
   proceed(batch.next)
  }
 }
 const errorView=error&&<Alert showIcon type="error" message={error} closable onClose={()=>fail('')}/>
 async function act(fn:()=>Promise<void>){
  pending(n=>n+1);fail('')
  try{await fn()}catch(e){
   const k=String(e)
   if(typeof e==="object"&&e&&"ambiguous" in e)fail("同名事项，请选择具体案卷再操作。")
   else if(fatal(e))disconnect(fatal(e)!)
   else fail(messages[k as Fault]||'操作未确认，已保留输入，请核对后重试。')
  }finally{pending(n=>n-1)}
 }
 async function refresh(destination=nav){
  const d=(await work('desk')).desk
  if(d){setDesk(d);append([]);if(!current)proceed(d.proposals.length===12?d.proposals.at(-1)!.id:'')}
  if(current&&nav===2)await loadProposals(current)
  if(destination===0){
   const intervention=(await work({inbox:{filter:'attention',cursor:''}})).inbox
   showAttention(!!intervention?.items.length)
  }
  if(proposal)await relatedCase(proposal.matter)
 }
 async function inbox(group=filter,after=''){
  const seq=++inboxRequest.current
  const r=(await work({inbox:{filter:group,cursor:after}})).inbox
  if(!r||seq!==inboxRequest.current)return
  setLetters(old=>after?[...old,...r.items]:r.items);setCursor(r.next)
 }
 async function dossier(id:string,stack=lastCase.current===id?letterPages:['']){
  const seq=++loadSeq.current
  const [d,mail]=await Promise.all([work({case:id}),work({list_case_letters:{matter_id:id,cursor:stack.at(-1)||''}})])
  if(seq!==loadSeq.current)return
  const r=d.case
  if(r&&mail.letters)r.letters=mail.letters.items
  nextPage(mail.letters?.next||'');paging(stack);lastCase.current=id
  setData(r);await loadProposals(id);return r
 }
 function cancel(){
  manual(undefined);bindCopy(undefined);exportList([]);target(undefined);setParent(undefined);setPrevious(undefined);setReply('');compose(false);fail('')
 }
 function closePacket(){
  setPacket(undefined);write('');edit(false);note('');check(false);hits(undefined);setSentAt('');fail('')
 }
 function dismiss(){
  restore(undefined)
  cancel();closePacket();setLetter(undefined);setProposal(undefined);setExcerpt(undefined);setPage(undefined);setSettings(false);setSelected([]);pickFiles([]);setFile('');name('');label('');modify(empty)
 }
 function go(i:number){
  ++inboxRequest.current;dismiss();setMenu(false);setNav(i);if(i===0){setFilter('pending');setLetters([]);setCursor('');proceed('')}pick('');setData(undefined);++loadSeq.current
  void act(async()=>{await refresh(i);if(i===0||i===1&&(!letters.length||nav===0||nav===1))await inbox(i===0?'pending':filter)})
 }
 function openCase(id:string){
  dismiss();pick(id);setNav(2);setData(undefined);void act(async()=>{await dossier(id)})
 }
 function restart(q:Params){
  if(!q.matter_id)return
  openCase(q.matter_id);restore(q);pickFiles(q.case_files||[]);setSelected(q.messages)
 }
 async function show(id:string){
  const r=await work({packet:id})
  if(r.packet){closePacket();setPacket(r.packet);write(r.packet.body)}
 }
 const open=(id:string)=>void act(()=>show(id))
 useEffect(()=>{
  const deepLink=()=>{const id=window.location.hash.match(/^#review\/([\w-]+)$/)?.[1];if(id)leave(()=>{dismiss();setNav(3);open(id)})}
  void act(async()=>{await Promise.all([refresh(),inbox()]);deepLink()})
  window.addEventListener('hashchange',deepLink)
  const interval=window.setInterval(()=>{commands.ledger().then(l=>warn(l.first_invalid)).catch(()=>{});commands.health().catch((e:unknown)=>fatal(e)?disconnect(fatal(e)!):fail(messages.timeout))},15000)
  return ()=>{clearInterval(interval);window.removeEventListener('hashchange',deepLink)}
 },[])
 const owner=(id:string)=>desk.cases.find(m=>m.id===id)?.title||'未命名事项'
 const reviewRows=(rows:Card[])=>rows.map(c=><button className="line" key={c.id} onClick={()=>open(c.id)}><div><b>{c.title}</b><small>{c.internal?'内部意见':'对外回复'} · 第 {c.version} 版 {c.target&&targetName(c.target)}</small></div><Tag color={c.state==='unknown'?'error':c.decision?'default':'blue'}>{states.get(c.state||c.decision)||'待复核'}</Tag><RightOutlined/></button>)
 const proposals=(rows:Proposal[])=>rows.map(a=><button className="line" key={a.id} onClick={()=>{setProposal(a);modify(a.changes);setConflict(false);if(!desk.cases.some(c=>c.id===a.matter))void act(()=>relatedCase(a.matter))}}><div><b>{owner(a.matter)}</b><small>{a.changes.progress} · {a.changes.next}</small></div><RightOutlined/></button>)
 function mutateProposal(choice:string){
  if(!proposal)return
  void act(async()=>{
   try{
    const r=await work({proposal:{choice,version:proposal.version,id:proposal.id,changes}})
    await refresh()
    if(choice==='rebuild'&&r.id){setProposal({...proposal,id:r.id,version:1,changes,base:activeProposal?.version??0});setConflict(false)}
    else setProposal(undefined)
   }catch(e){if(e==='conflict'||String(e).includes('409')){setConflict(true);await refresh()}else throw e}
  })
 }
 function openLetter(l:Letter){
  const suggested=Array.from(l.message.body.trim().split('\n')[0]||l.target.name).slice(0,36).join('')
  setLetter(l);name(suggested);linkTo('');modify(empty);setFile('');fail('')
 }
 const mail=<>{letters.map(l=><button className="line" key={JSON.stringify(l.message.source)} onClick={()=>openLetter(l)}><div><b>{l.target.name}</b><small>{l.message.body||'附件消息'}</small></div>
 {!filter&&<Tag>{filters.get(l.status)||l.status}</Tag>}<span className="time">{fmt(l.at)}</span><RightOutlined/></button>)}{cursor&&<Button disabled={locked} onClick={()=>act(()=>inbox(filter,cursor))}>更多来件</Button>}</>
 async function triage(choice:string,respond=false){
  if(!letter)return
  const r=await work({triage:{choice,source:letter.message.source,matter_id:choice==='create'?null:linkTitle||null,title:choice==='create'?title:choices.find(c=>c.id===linkTitle)?.title||'',changes}})
  setLetter(undefined);setLetters(old=>old.filter(l=>!same(l.message.source,letter.message.source)))
  const latest=(await work('desk')).desk
  if(latest)setDesk(latest)
  if(choice==='propose'&&r.id){
   const created=latest?.proposals.find(item=>item.id===r.id)
   if(created){if(!latest?.cases.some(c=>c.id===created.matter))await relatedCase(created.matter);setProposal(created);modify(created.changes);setConflict(false)}
  }
  if(r.id&&respond){pick(r.id);await dossier(r.id);target(letter.target);compose(true)}
 }
 function startCompose(from?:Packet){
  void act(async()=>{
   const m=from?.card.matter||current
   cancel();pick(m);await dossier(m)
   const result=await work({list_case_exports:m})
   exportList(result?.exports?.filter(f=>f.saved&&f.applied>0)||[])
   const previousTarget=from?.card.target
   if(previousTarget?.target_type==='manual')manual({channel:previousTarget.kind,name:previousTarget.name,description:previousTarget.conversation})
   if(from){
    setParent(from.card.internal?from.card.id:from.card.derived??undefined)
    if(!from.card.internal)setPrevious(from.card.id)
    setReply(from.card.internal&&from.card.decision!=='edited'?from.source?.opinion.recommended_actions.map(x=>x.text).join('\n')||'':from.body)
   }
   closePacket();compose(true)
  })
 }
 async function save(){
  const source=local?{scope:'local',message:local.channel,revision:1}:recipient?.source
  if(!source)return
  const r=await work({draft:{target:source,local,copy,matter:current,body:reply,parent,previous}})
  cancel();await refresh();if(r.id)await show(r.id)
 }
 function actionCall(op:string,item:string,value=''){
  if(op==='done'&&active?.due&&!value){
    Modal.confirm({title:'本案还有未结硬期限',content:'完成行动后，期限仍会标红并提醒。',okText:'完成并保留跟踪',cancelText:'先查看期限',onOk:()=>actionCall(op,item,'保留跟踪'),onCancel:()=>document.getElementById('deadline-panel')?.scrollIntoView()})
    return
  }
  void act(async()=>{await work({action:{matter:current,op,item,value}});label('');await dossier(current);await refresh()})
 }
 function material(l:Letter){
  const source=l.message.source
  async function reload(){
   if(letter){
    const fresh=(await work({letter:source})).letter
    if(fresh){
     setLetter(prev=>prev&&same(prev.message.source,source)?fresh:prev)
     setLetters(list=>list.map(item=>same(item.message.source,source)?fresh:item).filter(item=>!filter||item.status===filter))
    }
   }
   if(current)await dossier(current)
  }
  return l.message.materials.map(m=><div key={String(m.document)+m.id} className="file"><b>{m.name}</b>
  {!m.available?<><p>个人权限无法获取，需手动导入。未授权分析。</p><div className="bar"><Input aria-label="本地附件名" placeholder="投递区内的文件名" value={file} onChange={e=>setFile(e.target.value)}/>
  <Button disabled={!file.trim()||locked} onClick={()=>act(async()=>{await work({bind:{source,filename:file,attachment:m.id}});setFile('');await reload()})}>绑定本地文件</Button></div></>:
  <Button disabled={locked} onClick={()=>act(async()=>{setSelected([]);pickFiles([]);await commands.authorizeMaterial({source,material:m,allow:!m.authorized});await reload()})}>{m.authorized?'撤销分析授权':'允许分析片段'}</Button>}</div>)
 }
 async function spot(s:SourceRef){
  const r=await work({check:s})
  if(r.difference){fail('原消息已变化。原文「'+r.difference.before+'」 现状「'+r.difference.after+'」');return false}
  return true
 }
 async function decide(decision:string){
  if(!packet||!p)return
  const r=await work({review:{id:p.id,decision,expected:packet.digest,body:decision==='edited'?body:'',reason}})
  if(r.difference){fail('原消息已变化。原文「'+r.difference.before+'」 现状「'+r.difference.after+'」');return}
  await refresh();await show(p.id)
 }
 async function deliver(api:boolean){
  if(!p)return
  const r=await work({deliver:{id:p.id,api}})
  if(r.difference){fail('原消息已变化。原文「'+r.difference.before+'」 现状「'+r.difference.after+'」');return}
  await refresh();await show(p.id)
 }
 const issue=desk.reviews.filter(c=>c.state==='unknown')
 const todo=desk.reviews.filter(c=>!c.decision||(!c.internal&&bucket(c)===1))
 const selectedReviews=desk.reviews.filter(c=>bucket(c)===tab&&(!c.internal||!c.decision||tab===2))
 const brief=active&&<><div className="summary"><div><h2>{active.title}</h2>{active.progress.length+active.next.length>240?<details><summary>{active.progress.slice(0,90)}… 展开进展及下一步</summary>{active.progress}<p>{active.next}</p></details>:<span>{active.progress||'待确认进展'} · {active.next||'待定下一步'}</span>}</div><strong>{active.due?'最早硬期限 '+fmt(active.due):'暂无硬期限'}</strong></div>
 <div className="bar"><Button type="primary" disabled={active.state!=="open"} onClick={()=>startCompose()}>起草对外回复</Button><Button onClick={()=>leave(()=>{pick('');setSelected([]);pickFiles([]);label('')})}>全部事项</Button></div></>
 const saved=async(id:string)=>{await refresh();openCase(id)}
 const areas=[
 <div className="stack" key="day">
  <section><Deadlines act={act} busy={locked} owner={owner} open={openCase}/></section>
  {attention&&<Alert type="warning" showIcon message="有来件需要人工介入，请核对附件或补充原件。" action={<Button onClick={()=>{dismiss();setNav(1);setFilter('attention');setLetters([]);setCursor('');void act(()=>inbox('attention'))}}>查看来件</Button>}/>}
  {issue.length>0&&<section className="warn"><h2>交付待核实</h2>{reviewRows(issue)}</section>}
  <div className="cols"><Queue title="待分诊来件" none={!letters.length}>{mail}</Queue>
  <Queue title="待确认变更" none={!desk.proposals.length}>{proposals([...desk.proposals,...additional])}{moreProposals&&<Button onClick={()=>act(()=>loadProposals('',moreProposals))}>更多提案</Button>}</Queue></div>
  <Queue title="待复核与交付" none={!todo.length}>{reviewRows(todo)}</Queue>
 </div>,
 <section key="inbox"><div className="bar">{Array.from(filters,([k,v])=><Button type={filter===k?'primary':'text'} key={k} onClick={()=>{setFilter(k);setLetters([]);setCursor('');void act(()=>inbox(k))}}><span>{v}</span><span className="group-count">{k?desk.inbox_counts.find(x=>x[0]===k)?.[1]||0:desk.inbox_counts.reduce((a,x)=>a+x[1],0)}</span></Button>)}</div>
 {mail}{!letters.length&&!cursor&&!locked&&<p className="time">暂无{filters.get(filter)}来件</p>}</section>,
 <div className="stack" key="case">
 <CaseBrowser visible={!active} fallback={desk.cases} open={openCase}/>
 {active?<><section>{brief}<div className="bar">{active.state==='open'?<CaseEditor item={active} done={saved}/>:<Tag>{active.state==='closed'?'已结案':active.state==='voided'?'已作废':'已归档'}</Tag>}<span>{[active.info.requester,active.info.counterparty,active.info.category,active.info.risk_level].filter(Boolean).join(' · ')}</span></div>{active.info.summary&&<p>{active.info.summary}</p>}<Lifecycle key={current} item={active} changed={async()=>{await dossier(current);await refresh()}}/></section>
 <Files key={current} picks={picks} pick={pickFiles} item={active} files={data?.files||[]} done={async()=>{await dossier(current);await refresh()}}><Redline key={nav+current} matter={active?.id} files={data?.files} act={act} busy={locked} errors={errorView}/></Files><section><h2>行动清单</h2><div className="bar"><Input aria-label="行动内容" placeholder="下一项行动" value={action} onChange={e=>label(e.target.value)}/><Button disabled={!action.trim()||active.state!=='open'} onClick={()=>actionCall('add','',action)}>新增行动</Button></div>
 {data?.actions.map(a=><div className="row scopes" key={a.id}><div><b>{a.label}</b>　{a.state==='cancelled'?'已取消':a.state==='done'?'已完成':a.state==='blocked'?'等待前置行动':'进行中'}<small>{a.planned_at&&'计划 '+fmt(a.planned_at)} {a.requires.map(i=><Button key={i} onClick={()=>actionCall('remove',a.id,i)}>解除前置 · {data.actions.find(x=>x.id===i)?.label}</Button>)}</small></div>
 {active.state==='open'&&!['done','cancelled'].includes(a.state)&&<><ActionTools a={a} call={actionCall}/><Select aria-label="确认优先级" options={['高','中','低'].map((v,i)=>({value:i+1,label:v+'优先级'}))} value={a.priority} onChange={x=>actionCall('priority',a.id,String(x))}/>
 <Select aria-label="增加前置行动" placeholder="增加前置" value={null} options={data.actions.filter(b=>b!==a&&!['done','cancelled'].includes(b.state)&&!a.requires.includes(b.id)).map(b=>({label:b.label,value:b.id}))} onChange={x=>actionCall('depend',a.id,String(x))}/>
 <Button onClick={()=>actionCall(a.state==='blocked'?'resume':'done',a.id)}>{a.state==='blocked'?'恢复行动':'完成'}</Button></>}</div>)}</section>
 <section><h2>材料与附件</h2>
 {letterPages.length>1&&<Button disabled={locked} onClick={()=>act(async()=>{await dossier(current,letterPages.slice(0,-1))})}>上一页材料</Button>}
 {later&&<Button disabled={locked} onClick={()=>act(async()=>{await dossier(current,[...letterPages,later])})}>下一页材料</Button>}{!data?.letters.length&&<p className="time">暂无已关联材料</p>}{data?.letters.map(l=><div className="hit" key={JSON.stringify(l.message.source)}><b>{l.target.name}</b><p>{l.message.body}</p>{material(l)}
 <Checkbox checked={selected.some(x=>same(x,l.message.source))} onChange={e=>{const on=e.target.checked;void act(async()=>{if(on&&l.old&&!(await spot(l.message.source)))return;setSelected(old=>{const other=old.filter(x=>!same(x,l.message.source));return on?[...other,l.message.source]:other})})}}>{l.old?'已核对原消息现状，纳入分析':'纳入本次分析'}</Checkbox></div>)}</section>
 <section><h2>待确认变更</h2>{proposals(caseProposals)}{moreProposals&&<Button onClick={()=>act(()=>loadProposals(active.id,moreProposals))}>更多提案</Button>}</section>
 <section><h2>内部意见与外发稿</h2><Reviews key={active.id} matter={active.id} fallback={desk.reviews.filter(c=>c.matter===active.id)} render={reviewRows} empty="暂无复核包"/></section></>:null}
 <section><Workspace resume={resume} key={current+(resume?.supersedes_package_id||'')} picks={picks} updateMessages={setSelected} updatePicks={pickFiles} library={false} matter={active?.title} matterId={active?.id} selected={selected} {...{live,messages,disconnect,refresh,onOpen:open}}/></section>
 </div>,
 <section key="review"><div className="heading"><h2>复核记录</h2> <div className="bar"><Input placeholder="输入复核编号直达" aria-label="复核编号" value={deep} onChange={e=>setDeep(e.target.value)}/><Button disabled={!deep} onClick={()=>open(deep)}>打开复核包</Button></div></div><div className="bar">{buckets.map((t,i)=><Button key={t} type={tab===i?'primary':'text'} onClick={()=>setTab(i)}><span>{t}</span><span className="group-count">{desk.review_counts.find(x=>x[0]===String(i))?.[1]||0}</span></Button>)}</div>
 <Reviews key={tab} bucket={String(tab)} fallback={selectedReviews} render={reviewRows} empty={'暂无'+buckets[tab]+'记录'}/>
</section>,
 <section key="library"><Workspace library importing={importing} closeImport={()=>importData(false)} {...{live,messages,disconnect,refresh,onOpen:open}}/></section>
 ]
 const navigation=<nav><strong>法务工作台</strong>{entries.map((item,i)=>{const Icon=icons[i];return <button key={item} aria-current={i===nav?'page':undefined} onClick={()=>leave(()=>go(i))}><Icon/>{item}</button>})}<button onClick={()=>{setMenu(false);setSettings(true)}}><SettingOutlined/>设置与诊断</button></nav>
 return <div className="shell"><aside>{navigation}</aside>
 <main><header><Button className="mobile" icon={<MenuOutlined/>} aria-label="打开导航" onClick={()=>setMenu(true)}/><h1>{entries[nav]}</h1><Finder jump={h=>{
 if(h.domain==='事项'||h.domain==='案卷原件')openCase(h.matter)
 else if(h.domain==='飞书来信'){dismiss();void act(async()=>{const r=await work({letter:{scope:h.matter,message:h.id,revision:h.ordinal}});if(r.letter)openLetter(r.letter)})}
 else {dismiss();open(h.id)}
 }}/><Jobs open={id=>leave(()=>open(id))} retry={q=>leave(()=>restart(q))}/><span className="time">{fmt(Date.now()).slice(0,10)}</span><Button aria-label="刷新工作台" icon={<ReloadOutlined/>} loading={locked} onClick={()=>leave(()=>current&&nav===2?void act(async()=>{await dossier(current);await refresh()}):go(nav))}/>{(nav===0||nav===2)&&<CaseEditor done={saved}/>}{nav===4&&<Button type="primary" onClick={()=>importData(true)}>导入资料</Button>}</header>
 {alarm!=null&&<Alert banner type="error" showIcon message={'审计账本第 '+alarm+' 条校验异常，请暂停写入与交付。保留原始数据，只读核对备份及签名检查点，并在设置中重新检查。'}/>}
 {errorView}{areas[nav]}</main>
 <Drawer title="导航" width={260} placement="left" open={menu} destroyOnHidden onClose={()=>setMenu(false)}>{navigation}</Drawer>
 <Drawer title="设置与诊断" width={680} destroyOnHidden open={settings} onClose={()=>{setSettings(false);void act(async()=>{await refresh();if(current)await dossier(current)})}}>
 {errorView}{status}{settings&&<Preservation act={act} busy={locked}/>}<h2>材料与运行方式</h2><p>{live?'已启用外部 Codex，逐次预览后发送':'离线回放，不向外部发送材料'} · {desk.api?'飞书接口需另验发信权限':'飞书接口发送已关闭'}</p>
 <h2>飞书个人接入</h2><Personal busy={locked} act={act} clear={()=>{setLetters([]);setSelected([]);pickFiles([]);setData(undefined);setDesk({cases:[],reviews:[],proposals:[],api:false,inbox_counts:[],review_counts:[]})}} select={(source,m,explicit)=>{dismiss();setNav(2);void act(async()=>{const result=(await work('desk')).desk;if(result){setDesk(result);const id=explicit||await findLinked(m);if(id){pick(id);await dossier(id);setSelected([source])}}})}}/></Drawer>
 <Drawer title="来件分诊" width={540} open={!!letter} destroyOnHidden onClose={()=>setLetter(undefined)}>
 {letter&&<div className="fields">{errorView}<strong>{targetName(letter.target)}</strong><div className="hit">{letter.message.body}</div>{material(letter)}
 {letter.matter?<Button onClick={()=>openCase(letter.matter!)}>查看关联事项</Button>:letter.status!=='processed'&&letter.status!=='ignored'&&<>
 <label>事项名称<Input aria-label="事项名称" value={title} onChange={e=>name(e.target.value)} placeholder="为新事项命名"/></label>
 <div className="bar"><Button disabled={locked||!title.trim()} type="primary" onClick={()=>act(()=>triage('create',true))}>立案并起草回复</Button><Button disabled={locked||!title.trim()} onClick={()=>act(()=>triage('create'))}>确认立案</Button></div>
 {desk.cases.length>0&&<><b>或选择已有事项</b><div className="bar">{desk.cases.slice(0,3).map(c=><Button key={c.id} className="pick-case" aria-pressed={linkTitle===c.id} type={linkTitle===c.id?'primary':'default'} onClick={()=>linkTo(c.id)}>{desk.cases.filter(x=>x.title===c.title).length>1?caseLabel(c):c.title}</Button>)}</div>
 {desk.cases.length>3&&<Select showSearch placeholder="搜索所有事项" aria-label="已有事项" value={linkTitle||undefined} filterOption={false} onSearch={q=>act(()=>lookupCases(q))} options={choices.map(c=>({label:caseLabel(c),value:c.id}))} onChange={linkTo}/>}
 <Button disabled={locked||!choices.some(c=>c.id===linkTitle)} onClick={()=>act(()=>triage('link'))}>关联已有事项</Button>
 <Fields value={changes} onChange={modify}/><Button disabled={locked||!choices.some(c=>c.id===linkTitle)||!Object.values(changes).some(v=>v?.length)} onClick={()=>act(()=>triage('propose'))}>生成变更提案</Button></>}
 <div className="bar"><Button onClick={()=>act(()=>triage('read'))}>知悉</Button><Button onClick={()=>act(()=>triage('ignore'))}>忽略</Button></div></>}</div>}</Drawer>
 <Modal title="确认事项变更" open={!!proposal} footer={null} onCancel={()=>setProposal(undefined)} destroyOnHidden>
 {proposal&&<div className="fields">{errorView}<b>{activeProposal?.title}</b>
 {(conflict||activeProposal?.version!==proposal.base)&&<Alert type="warning" message="事项版本已变化，输入已保留" description={<>最新进展　{activeProposal?.progress||'无'}<br/>最新下一步　{activeProposal?.next||'无'}<div className="bar"><Button onClick={()=>mutateProposal('rebuild')}>基于最新事项重建</Button><Button onClick={()=>mutateProposal('close')}>关闭过时建议</Button></div></>}/>}
 <Fields value={changes} onChange={modify}/><span className="time">清空某一项可只采纳另一项。</span>
 <div className="bar"><Button type="primary" disabled={locked||conflict||activeProposal?.version!==proposal.base} onClick={()=>mutateProposal('approve')}>确认变更</Button><Button onClick={()=>mutateProposal('reject')}>驳回建议</Button></div></div>}
 </Modal>
 <Modal title={parent?'转为外发稿':'起草外发稿'} open={composing} destroyOnHidden onCancel={()=>leave(cancel,composingDirty)} okText="提交复核" cancelText="取消" okButtonProps={{disabled:(local?!local.name.trim():!recipient)||!reply.trim()||locked}} onOk={()=>act(save)}>
 <div className="fields">{errorView}<b>{active?.title}</b>
 <Select aria-label="交付渠道" value={local?.channel||'feishu'} options={[{value:"feishu",label:"飞书原消息"},...Array.from(channels,([value,label])=>({value,label}))]} onChange={channel=>{target(undefined);manual(channel==='feishu'?undefined:{channel,name:'',description:''})}}/>
 {local?<><Input aria-label="收件人名称" placeholder="收件人名称（必填）" value={local.name} onChange={e=>manual({...local,name:e.target.value})}/><Input placeholder="地址、群名或交付说明" value={local.description} onChange={e=>manual({...local,description:e.target.value})}/><small>仅人工交付，不会向该渠道自动发送。</small></>:
 <Select aria-label="唯一收件目标" placeholder="选择唯一收件目标" value={recipient?JSON.stringify(recipient.source):undefined} options={data?.letters.map(l=>({value:JSON.stringify(l.message.source),label:targetName(l.target)+' · '+l.message.body.slice(0,30)}))} onChange={id=>target(data?.letters.find(l=>JSON.stringify(l.message.source)===id)?.target)}/>}
 {exports.length>0&&<Select allowClear aria-label="绑定红线副本" placeholder="绑定已核验的红线副本（仅手动交付）" value={copy?.export_id} options={exports.map(f=>({value:f.export_id,label:f.name+' · '+f.hash.slice(0,10)+' · 跳过 '+f.skipped+' 处'}))} onChange={id=>{const f=exports.find(x=>x.export_id===id);bindCopy(f?{export_id:id,hash:f.hash}:undefined)}}/>}
 {recipient&&<strong>{targetName(recipient)}</strong>}{parent&&<p>继承原意见的引用和缺失材料，请逐项核对后另行批准。</p>}
 {later&& !local&&<Button onClick={()=>act(async()=>{target(undefined);await dossier(current,[...letterPages,later])})}>下一页飞书目标</Button>}
 {letterPages.length>1&&!local&&<Button onClick={()=>act(async()=>{target(undefined);await dossier(current,letterPages.slice(0,-1))})}>上一页飞书目标</Button>}
 <Input.TextArea aria-label="外发正文" rows={6} placeholder="仅填入准备对外发送的正文" value={reply} onChange={e=>setReply(e.target.value)}/></div>
 </Modal>
 <Drawer width={690} title={p?.internal?'内部意见复核':'外发稿复核与交付'} open={!!packet} onClose={()=>leave(closePacket,reviewDirty)} destroyOnHidden>
 {packet&&p&&<div className="fields">
 {errorView}<div><Tag color="blue">{states.get(p.state||p.decision)||'待复核'}</Tag>{p.title} · 第 {p.version} 版 <code>{p.id}</code></div>
 {p.target&&<div className="recipient"><b>{targetName(p.target)}</b><div>{p.target.target_type==='manual'?'人工交付':'回复原消息 · '+p.target.source.message+' · 修订 '+p.target.source.revision} · {packet.valid?'核验一致':'请重新核对'}</div></div>}
 {packet.copy&&<p>交付副本 SHA-256 · <code>{packet.copy.hash}</code>　请核对发送文件与留存的版本一致。</p>}
 {p.comm&&<small>交付记录 · {p.mode==='manual_handoff'?'人工交付':'飞书 API'} · {packet.dispatched_at?fmt(packet.dispatched_at):'时间未记载'} · {packet.auth_method||'认证方式未知'} · {packet.archive?'已归档':'未归档'}　{packet.note}</small>}
 {!packet.valid&&<Alert type="error" message="来源内稿、原文、权限、事项或依据已变化，请重新派生并复核。"/>}
 {packet.old&&!p.comm&&<Checkbox checked={checked} onChange={e=>{if(!e.target.checked){check(false);return}void act(async()=>{if(p.target)check(await spot(p.target.source))})}}>已人工核对原消息现状（联网时同时点查）</Checkbox>}
 {!packet.source&&!p.internal&&<small>人工起草 · 未关联正式依据及缺失材料</small>}
 {packet.source&&<div><b>引用效力</b>　{packet.source.citations.every(c=>c.current)?'现行有效':'存在失效依据'}<br/><b>缺失材料</b>　{packet.source.opinion.missing_information.join('、')||'无'}</div>}
 {p.decision==='edited'&&<details open><summary>修改差异 · {packet.reason}</summary><Diff before={packet.original} after={packet.body}/></details>}
 {editing?<><Diff before={packet.original} after={body}/><Input.TextArea rows={5} aria-label="修改定稿" value={body} onChange={e=>write(e.target.value)}/></>:(!p.internal||p.decision==='edited')&&<div className="hit">{packet.body}</div>}
 {p.decision&&<small>{packet.actor==='self'?'本人':packet.actor} · {fmt(packet.at)}　{packet.reason} {packet.note}</small>}
 {!p.decision&&<>
 <Input aria-label="决定说明" value={reason} placeholder={editing?'修改摘要（必填）':'补件或驳回原因'} onChange={e=>note(e.target.value)}/>
 <div className="bar">
 {editing?<Button type="primary" disabled={locked||!packet.valid||!body.trim()||body===packet.original||!reason.trim()} onClick={()=>act(()=>decide('edited'))}>改后通过</Button>:<Button type="primary" disabled={locked||!packet.valid} onClick={()=>act(()=>decide('as_is'))}>原样通过</Button>}
 <Button onClick={()=>leave(()=>{edit(!editing);write(packet.original);note('')},reviewDirty)}>{editing?'放弃修改':'修改正文'}</Button>
 <Button disabled={!reason.trim()||locked} onClick={()=>act(()=>decide('needs_information'))}>要求补件</Button><Button disabled={!reason.trim()||locked} onClick={()=>act(()=>decide('rejected'))}>驳回</Button></div></>}
 {p.internal&&bucket(p)===2&&(packet.successor?<Tag color="green">已有后继版本</Tag>:packet.source&&<Button onClick={()=>restart({supersedes_package_id:p.id,matter_id:p.matter,question:packet.source!.question,messages:[],references:[]})}>基于本意见补充材料并续审</Button>)}
 {p.internal&&bucket(p)!==2&&<Button disabled={!packet.valid} onClick={()=>leave(()=>startCompose(packet),reviewDirty)}>转为外发稿</Button>}
 {!p.internal&&!packet.successor&&bucket(p)===2&&<Button onClick={()=>leave(()=>startCompose(packet),reviewDirty)}>起草新版本</Button>}
 {!p.internal&&['edited','as_is'].includes(p.decision)&&!p.comm&&<div><p>需在本机通过触控 ID 或登录密码确认。</p><div className="bar"><Button type="primary" disabled={!packet.valid||locked} onClick={()=>act(()=>deliver(false))}>确认手动交付</Button>{desk.api&&p.target?.target_type==="reply"&&!packet.copy&&<Button disabled={!packet.valid||locked} onClick={()=>act(()=>deliver(true))}>确认飞书发送</Button>}</div></div>}
 {p.state==='queued'&&p.mode==='manual_handoff'&&<><Button disabled={!packet.valid} onClick={()=>navigator.clipboard.writeText(packet.body).catch(()=>fail('无法访问剪贴板，请手动复制。'))}>复制定稿</Button>
 <label>实际发送时间<CalendarField label="实际发送时间" time value={sentAt} change={setSentAt}/></label>
 <Input aria-label="发送备注" placeholder="发送备注或回执" value={reason} onChange={e=>note(e.target.value)}/>
 <div className="bar">{[false,true].map(uncertain=><Button key={String(uncertain)} disabled={locked||!reason.trim()} onClick={()=>act(async()=>{await work({cancel_unsent_handoff:{comm_id:p.comm!,reason,uncertain}});await refresh();await show(p.id)})}>{uncertain?'异常补记，转待核实':'确未发出，取消队列'}</Button>)}</div>
 <Button type="primary" disabled={!packet.valid||locked||!reason.trim()} onClick={()=>act(async()=>{await work({confirm_manual_handoff:{comm_id:p.comm!,sent_at:sentAt?shanghai(sentAt):String(Date.now()),note:reason}});await refresh();await show(p.id)})}>确认已手动发送{sentAt?'':'（现在）'}</Button></>}
 {p.state==='unknown'&&<><Alert type="warning" message="交付结果不明，请核实后定性。禁止重发。"/>
 {p.mode==="feishu_api"&&<Button onClick={()=>act(async()=>hits((await work({matches:p.comm!})).matches))}>查找本人同文消息</Button>}{matches&&<p>{matches.join('、')||'未查到匹配，不能据此认定未送出'}</p>}
 <Input value={reason} placeholder="回执或核实原因" onChange={e=>note(e.target.value)}/><div className="bar">{[true,false].map(accepted=><Button key={String(accepted)} disabled={!reason.trim()||locked} onClick={()=>act(async()=>{await work({reconcile_unknown_communication:{comm_id:p.comm!,accepted,note:reason}});await refresh();await show(p.id)})}>{accepted?'确认已送达':'确认未送出'}</Button>)}</div></>}
 {packet.source&&<Product d={packet.source} open={chunk=>act(async()=>{const e=await commands.getCitationExcerpt(packet.source!.artifact_id,chunk);setPage(await pageFor(chunk));setExcerpt(e)})}/>}</div>}</Drawer>
 <EvidenceDrawer page={page} excerpt={excerpt} close={()=>{setPage(undefined);setExcerpt(undefined)}}/>
 </div>
}

type Fault=Extract<ApiFault,string>
