import {Compare} from './Advice'
import {fmt,leave,useDirty} from './Desktop'
import {useEffect,useState,type ReactNode} from 'react'
import {Alert,Tabs,Button,Checkbox,Drawer,Input,Modal,Select,Tag} from 'antd'
import {commands,type IntakePreview, type FilePick,type CaseInfo,type Case_Serialize as Case,type CaseFile_Serialize as CaseFile,type Segment} from './Rpc'

// Preserve an ambiguous source stamp verbatim instead of assuming the Mac's zone.
function receivedAt(stamp:string){
 if(!stamp)return ''
 if(/(?:[+-]\d\d:?\d\d|GMT|UTC|Z)(?:\s+\([^)]*\))?$/i.test(stamp)){
  const t=Date.parse(stamp)
  if(Number.isFinite(t))return '上海时间 '+fmt(t)
 }
 const wall=stamp.match(/^(\d{4})[-/.年](\d\d?)[-/.月](\d\d?)日?\s+(\d\d?):(\d\d)(?::\d\d)?$/)
 if(wall)return [wall[1],wall[2].padStart(2,'0'),wall[3].padStart(2,'0')].join('-')+' '+wall[4].padStart(2,'0')+':'+wall[5]
 return '原始时间 '+stamp
}
const blank:CaseInfo={title:'',source_channel:'local',requester:'',counterparty:'',category:'',risk_level:'',summary:''}
const channels=new Map([['local','本地'],['wechat','微信'],['email','邮件'],['verbal','口头'],['feishu','飞书']])
export function caseLabel(c:Case){
 return [c.title,c.info.counterparty||c.info.requester||'',c.id.slice(-6)].filter(Boolean).join(' · ')
}
export function CaseEditor({item,done}:{item?:Case,done:(id:string)=>Promise<void>}){
 const [info,update]=useState<CaseInfo>(),[saving,save]=useState(false),[error,fail]=useState('')
 const [mode,choose]=useState('manual'),[raw,paste]=useState(''),[preview,view]=useState<IntakePreview>()
 const [retry,retryWithEdits]=useState(false)
 const opened=!!info
 async function parse(content:string){
  save(true);fail('');view(undefined)
  try{
   const r=await commands.work({preview_intake:{channel:mode,content}})
   if(typeof r==='object'&&r.intake){view(r.intake);if(!retry)update(r.intake.info);else fail('已重新解析，保留了上次填写的内容。请核对原件与表单是否一致。');retryWithEdits(false)}
  }catch{fail('未能解析，请检查格式、体积和附件数。邮件限 25 MiB、10 个附件。')}
  finally{save(false)}
 }
 useEffect(()=>{
  if(!opened||mode!=='email'||saving||preview)return
  const timer=setInterval(()=>{void commands.droppedFile().then(f=>{if(f)void parse(f[0])}).catch(()=>fail('读取拖放文件失败'))},450)
  return ()=>clearInterval(timer)
 },[opened,mode,saving,preview])
 const initial=item?{...item.info,source_channel:item.info.source_channel||'local'}:blank
 const dirty=!!info&&(!!raw||JSON.stringify(info)!==JSON.stringify(initial))
 useDirty(dirty)
 const set=(key:keyof CaseInfo,value:string)=>info&&update({...info,[key]:value})
 async function submit(){
  if(!info||saving||mode!=='manual'&&!preview)return
  save(true);fail('')
  try{
   const r=await commands.work(preview?{confirm_intake:{ticket:preview.ticket,info}}:item?{edit_case:{matter_id:item.id,version:item.version,info}}:{create_local_case:info})
   if(typeof r==='object'&&r.id){update(undefined);await done(r.id)}
  }catch(e){retryWithEdits(!!preview);view(undefined);fail(e==='ticket_expired'?'受理预览已过期，请重新解析并核对原件。':e==='timeout'?'连接超时，请刷新事项核对是否保存。':e==='conflict'?'事项版本已变化，请刷新后再编辑。':'未保存。请检查标题长度、资料和引擎连接。')}
  finally{save(false)}
 }
 const fields=[['title','事项名称'],['requester','业务方'],['counterparty','相对方'],['category','事项类别']] as const
 return <><Button type={item?'default':'primary'} onClick={()=>{retryWithEdits(false);choose('manual');paste('');view(undefined);fail('');update(item?{...item.info,source_channel:item.info.source_channel||'local'}:blank)}}>{item?'编辑资料':'新建事项'}</Button>
 <Modal open={!!info} title={item?'编辑事项资料':'新建事项'} okText="保存事项" confirmLoading={saving} okButtonProps={{disabled:mode!=='manual'&&!preview||!info?.title.trim()||new TextEncoder().encode(info.title).length>256}} onOk={submit}
 maskClosable={false} onCancel={()=>{if(!saving)leave(()=>update(undefined),dirty)}}>
 {info&&<div className="fields">
 {error&&<Alert type={error.startsWith('已重新解析')?'warning':'error'} message={error}/>}
 {!item&&<><Tabs activeKey={mode} onChange={v=>leave(()=>{retryWithEdits(false);choose(v);view(undefined);paste('');update(blank);fail('')},dirty)} items={['manual','wechat','email'].map((key,i)=>({key,label:['手动录入','粘贴微信','导入邮件（.eml）'][i],disabled:saving}))}/>
 {mode==='wechat'&&<><Input.TextArea aria-label="微信原文" rows={4} value={raw} onChange={e=>{retryWithEdits(false);paste(e.target.value);view(undefined)}}/><Button loading={saving} disabled={!raw.trim()||new TextEncoder().encode(raw).length>48000} onClick={()=>parse(raw)}>解析微信记录</Button></>}
 {mode==='email'&&<Button className="drop" loading={saving} onClick={()=>commands.chooseFile().then(f=>{if(f)void parse(f[0])}).catch(()=>fail('选择失败'))}>选择或拖入邮件 .eml</Button>}
 {preview&&<Alert type="info" message="核对后再保存，原件默认未授权分析" description={[receivedAt(preview.date),...preview.attachments,...preview.notes].filter(Boolean).join(' · ')}/>}</>}
 {fields.map(([key,name])=><label key={key}>{name}{key==='title'?'（必填）':''}<Input autoFocus={key==='title'} aria-label={name} value={info[key]} onChange={e=>set(key,e.target.value)}/></label>)}
 <label>受理渠道<Select disabled={!!preview} aria-label="受理渠道" options={Array.from(channels,([value,label])=>({value,label}))} value={info.source_channel} onChange={s=>set('source_channel',s)}/></label>
 <label>风险等级<Select aria-label="风险等级" value={info.risk_level} options={['','低','中','高','重大'].map(value=>({value,label:value||'待评估'}))} onChange={s=>set('risk_level',s)}/></label>
 <label>事项摘要<Input.TextArea rows={3} value={info.summary} onChange={e=>set('summary',e.target.value)}/></label>
 </div>}</Modal></>
}
export function Files({item,files,done,picks,pick,children}:{children?:ReactNode,picks:FilePick[],pick:(p:FilePick[])=>void,item:Case,files:CaseFile[],done:()=>Promise<void>}){
 const [selected,select]=useState<Awaited<ReturnType<typeof commands.chooseFile>>>()
 const [series,setSeries]=useState(''),[busy,lock]=useState(false),[error,fail]=useState(''),[view,show]=useState<CaseFile>(),[parts,setParts]=useState<Segment[]>([])
 useEffect(()=>{
  let alive=true
  if(!commands.droppedFile)return
  const timer=window.setInterval(()=>{if(!busy&&!selected&&!document.querySelector('.ant-modal-content'))void commands.droppedFile().then(f=>{if(f&&alive){fail('');select(f)}}).catch(()=>{})},700)
  return ()=>{alive=false;clearInterval(timer)}
 },[busy,selected])
 async function attach(){
  if(!selected)return
  lock(true);fail('')
  try{await commands.work({attach_case_file:{matter_id:item.id,series_id:series||null,path:selected[0]}});select(null);setSeries('');await done()}
  catch{select(null);fail('入卷未确认。请刷新核对，如未入卷请检查原件格式、大小及权限后重新选择。')}
  finally{lock(false)}
 }
 async function read(file:CaseFile,after=0){
  lock(true);fail('')
  try{const result=await commands.work({case_segments:{matter_id:item.id,file_id:file.file_id,after}})
   if(typeof result==='object'&&result.segments){setParts(result.segments);show(file)}
  }catch{fail('无法读取原件，请重新打开。')}finally{lock(false)}
 }
 const versions=files.filter((f,i)=>files.findIndex(x=>x.series_id===f.series_id)===i)
 return <section><div className="heading"><h2>案卷原件</h2><div className="bar"><Compare files={files} id={item.id}/>{children}{item.state==='open'&&<Button loading={busy} onClick={()=>commands.chooseFile().then(f=>{if(f){select(f);fail('')}}).catch(()=>fail('无法打开文件选择器。'))}>选择原件</Button>}</div></div>
 <small>可拖入单个 DOCX、PDF 或图片。默认仅保存在本案，分析需另行授权。</small>
 {error&&<Alert type="error" message={error}/>}
 {files.map(f=><div className="row" key={f.file_id}><div><Tag>V{f.version_no}</Tag>{f.filename}<small>{f.segment_count} 段 · {f.analysis_authorized?'已授权':'未授权分析'}</small></div><Button disabled={busy} onClick={()=>read(f)}>查看原文</Button>
 <Button disabled={busy} onClick={async()=>{lock(true);fail('');try{await commands.work({authorize_case_file:{matter_id:item.id,file_id:f.file_id,version:f.auth_version,allow:!f.analysis_authorized}});pick(picks.filter(p=>p.file_id!==f.file_id));await done()}catch{fail('授权状态未确认，请刷新。')}finally{lock(false)}}}>{f.analysis_authorized?'撤销授权':'允许分析'}</Button>
 {f.analysis_authorized&&<Checkbox checked={picks.some(p=>p.file_id===f.file_id&&p.version===f.version_no&&p.auth_version===f.auth_version)} onChange={e=>{const others=picks.filter(p=>p.file_id!==f.file_id);pick(e.target.checked?[...others,{file_id:f.file_id,version:f.version_no,auth_version:f.auth_version}]:others)}}>选入材料</Checkbox>}</div>)}
 <Modal open={!!selected} title="确认原件归属" onCancel={()=>{select(null);setSeries('')}} okText="确认入卷" confirmLoading={busy} onOk={attach}>
 <div className="fields"><b>{caseLabel(item)}</b><p>{selected?.[1]}</p><Select aria-label="文件版本归属" value={series} onChange={setSeries} options={[{value:'',label:'作为新文件'},...versions.map(f=>({value:f.series_id,label:'追加至 '+f.filename+' · V'+(f.version_no+1)}))]}/></div></Modal>
 <Drawer title={view?.filename} width={650} open={!!view} onClose={()=>show(undefined)}>
 {parts.map(p=><p className="hit" key={p.ordinal}><b>第 {p.ordinal} 段　</b>{p.body}</p>)}
 <div className="bar"><Button disabled={busy||parts[0]?.ordinal===1} onClick={()=>view&&read(view,Math.max(0,parts[0].ordinal-11))}>上一页</Button>
 <Button disabled={busy||parts.at(-1)?.ordinal===view?.segment_count} onClick={()=>view&&read(view,parts.at(-1)?.ordinal)}>下一页</Button></div></Drawer>
 </section>
}
