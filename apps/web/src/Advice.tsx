import {useState} from 'react'
import {Alert,Button,Checkbox,Drawer,Modal,Select,Tag} from 'antd'
import {commands,type CaseFile_Serialize as File,type Detail,type DiffPage_Serialize as Diff} from './Rpc'

export function Advice({d,open}:{d:Detail,open:(id:string)=>void}){
 const o=d.opinion
 const [files,list]=useState<File[]>(),[source,choose]=useState(''),[matter,owner]=useState('')
 const [picks,pick]=useState<number[]>([]),[busy,lock]=useState(false),[error,fail]=useState('')
 const [message,notify]=useState('')
 async function start(){
  lock(true);fail('');notify('');pick([])
  try{
   const r=await commands.work({packet:d.package_id})
   if(typeof r==='string'||!r.packet)throw Error()
   const id=r.packet.card.matter
   const c=await commands.work({case:id})
   const docs=typeof c==='object'?c.case?.files.filter(f=>/\.docx$/i.test(f.filename)):[]
   if(!docs?.length){fail('请先在本案挂载 DOCX 原件。');return}
   owner(id);list(docs);choose(docs.length===1?docs[0].file_id:'')
  }catch{fail('无法核对本案原件，请重新打开意见。')}finally{lock(false)}
 }
 async function adopt(){
  if(!source||!picks.length||busy)return
  lock(true);fail('')
  try{
   const r=await commands.work({import_clause_edits:{key:{matter_id:matter,source_kind:'case_file',source_id:source},artifact_id:d.artifact_id,selected:picks}})
   if(typeof r==='string'||!r.redline_draft)throw Error()
   const missing=r.redline_draft.edits.filter(e=>e.paragraph_index<0).length
   notify('已载入 '+picks.length+' 条。'+(missing?missing+' 条需人工定位。':'')+'请在案卷原件中打开红线稿核对。');list(undefined)
  }catch{fail('载入未确认，请核对案卷、原件和草稿后重试。')}finally{lock(false)}
 }
 const refs=(ids:string[])=>ids.map(k=>k.startsWith('fact:')?<small key={k}>事实 · {d.coverage?.find(c=>c.key===k.split(':')[1])?.name} 第 {k.split(':')[2]} 段</small>:<Button key={k} size="small" type="link" onClick={()=>open(k)}>原文 {1+d.citations.findIndex(c=>c.chunk_id===k)}</Button>)
 return <>
 {!!o.clause_edit_proposals?.length&&<><h3>风险条款对照</h3>
 {o.clause_edit_proposals.map((p,i)=><div className="hit" key={i}><Tag color="orange">{p.risk_level}风险</Tag>{p.clause_path}　{refs(p.source_refs)}
 <p>原文　{p.quote_excerpt}</p><b>建议　{p.suggested_text||p.operation}</b><p>{p.rationale}</p>谈判底线　{p.negotiation_floor}</div>)}
 <Button loading={busy} onClick={start}>载入至红线草稿</Button>
 {message&&<Alert type="success" message={message}/>}
 {!files&&error&&<Alert type="error" message={error}/>}
 <Modal open={!!files} title="逐条确认合同修改" onCancel={()=>list(undefined)} confirmLoading={busy} okText="确认载入" onOk={adopt} okButtonProps={{disabled:!source||!picks.length}}>
 <div className="fields">{error&&<Alert message={error}/>}<Select aria-label="目标原件" value={source||undefined} placeholder="选择对应版本" onChange={choose} options={files?.map(f=>({value:f.file_id,label:f.filename+' · V'+f.version_no}))}/>
 {o.clause_edit_proposals.map((p,i)=><Checkbox key={i} checked={picks.includes(i)} onChange={e=>pick(e.target.checked?[...picks,i]:picks.filter(n=>n!==i))}>{p.clause_path}　{p.quote_excerpt} → {p.suggested_text||p.operation}</Checkbox>)}</div></Modal></>}
 {o.authorization_chain?.map((a,i)=><div className="hit" key={i}><b>授权链 · {a.subject}</b><p>{a.licensor} → {a.licensee}　{a.scope}</p>现有证据　{a.evidence}<p>缺失环节　{a.gap}</p>{refs(a.source_refs)}</div>)}
 {o.labor_checks?.map((a,i)=><div key={i}><div className="cols"><div className="hit">实体合规　{a.substantive}</div><div className="hit">程序合规　{a.procedural}</div></div>关键时点　{a.milestone} · 待补　{a.gap}{refs(a.source_refs)}</div>)}
 {o.timeline?.slice().sort((a,b)=>a.date.localeCompare(b.date)).map((a,i)=><p key={i}><Tag>{a.date}</Tag>{a.event}{refs(a.source_refs)}</p>)}
 {o.claim_map?.map((a,i)=><div className="hit" key={i}>主张　{a.claim}<p>证据　{a.evidence}</p>证明目的　{a.purpose}<p>缺口　{a.gap}</p>{refs(a.source_refs)}</div>)}
 </>
}
const names:Record<string,string>={Added:'新增',Deleted:'删除',Modified:'改动',Unchanged:'未变'}
export function Compare({files,id}:{files:File[],id:string}){
 const [visible,show]=useState(false),[diff,set]=useState<Diff>(),[old,left]=useState(''),[fresh,right]=useState('')
 const [only,filter]=useState(true),[pages,page]=useState([0]),[error,fail]=useState(''),[busy,lock]=useState(false)
 const docs=files.filter(f=>/\.docx$/i.test(f.filename))
 const prev=(f:File)=>docs.filter(d=>d.series_id===f.series_id&&d.version_no<f.version_no)
 const options=docs.filter(f=>prev(f).length)
 if(!options.length)return null
 const opts=(f:File)=>({value:f.file_id,label:f.filename+' · V'+f.version_no})
 async function read(a:string,b:string,changes_only=only,stack=[0]){
  left(a);right(b);filter(changes_only);page(stack);show(true);lock(true);fail('');set(undefined)
  try{const r=await commands.work({diff_case_file_versions:{matter_id:id,old_id:a,new_id:b,changes_only,after:stack.at(-1)!}})
   if(typeof r==='object')set(r.diff)
  }catch{fail('读取失败，请核对同一系列的两个 DOCX 版本后重试。')}finally{lock(false)}
 }
 const choose=(f:File)=>read(prev(f)[0].file_id,f.file_id)
 const selected=options.find(f=>f.file_id===fresh)
 return <><Button onClick={()=>choose(options[0])}>对比版本差异</Button>
 <Drawer title="对比版本差异" open={visible} onClose={()=>show(false)} width={780}>
 {selected&&<div className="fields versions"><label>回稿版本<Select disabled={busy} value={fresh} options={options.map(opts)} onChange={v=>choose(options.find(f=>f.file_id===v)!)}/></label>
 <label>原稿版本<Select disabled={busy} value={old} options={prev(selected).map(opts)} onChange={v=>read(v,fresh)}/></label>
 <Checkbox disabled={busy} checked={only} onChange={e=>read(old,fresh,e.target.checked)}>仅看差异段</Checkbox></div>}
 {error&&<Alert message={error} type="error"/>}
 {busy?'正在对齐段落…':diff&&<div className="preservation"><p>正文、修订与批注合计　{diff.counts.map(([k,n])=><Tag key={k}>{names[k]} {n}</Tag>)}</p>
 {!diff.rows.length&&'本页没有差异'}
 {diff.rows.map((r,i)=><div key={i} className="compare"><Tag color={r.kind==='Deleted'?'red':r.kind==='Added'?'green':'blue'}>{names[r.kind]}</Tag>{r.path}　{r.old!=null?'原第 '+(r.old+1)+' 段 ':''}{r.new!=null?'现第 '+(r.new+1)+' 段':''}
 <p>{r.prefix}<del>{r.before}</del><ins>{r.after}</ins>{r.suffix}</p></div>)}
 <Button disabled={pages.length===1} onClick={()=>read(old,fresh,only,pages.slice(0,-1))}>上一页</Button>
 <Button disabled={diff.next==null} onClick={()=>read(old,fresh,only,[...pages,diff.next!])}>下一页</Button></div>}</Drawer></>
}
