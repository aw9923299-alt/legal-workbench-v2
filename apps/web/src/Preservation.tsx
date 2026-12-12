import {leave,useDirty} from './Desktop'
import {useState, type ReactNode} from 'react'
import {Alert, Button, Modal, Card, Drawer, Input, Select, Tag} from 'antd'
import {FileWordOutlined} from '@ant-design/icons'
import {commands, type BackupRecord_Serialize, type DrillReport, type EditKind, type ParagraphHit,
  type ProofReport, type CaseFile_Serialize as CaseFile, type CaseExport_Serialize as CaseExport, type RedlineEdit, type Segment,type RedlineResult, type Version_Serialize} from './bindings'

const labels:Record<EditKind,string>={ReplaceText:'替换原文',InsertAfter:'在原文后插入',DeleteText:'删除原文',AddCommentOnly:'仅加批注'}
const blank=():RedlineEdit=>({paragraph_index:-1,clause_path:'',kind:'ReplaceText',expected:'',replacement:'',author:'',utc:'',comment:''})
const needsText=(e:RedlineEdit)=>e.kind==='ReplaceText'||e.kind==='InsertAfter'
const valid=(e:RedlineEdit)=>e.paragraph_index>=0&&e.expected.trim()&&(!needsText(e)||e.replacement.trim())&&
  (e.kind!=='ReplaceText'||e.expected!==e.replacement)&&(e.kind!=='AddCommentOnly'||e.comment.trim())

export function Redline({act,busy,errors,matter,files=[]}:{matter?:string,files?:CaseFile[],act:(fn:()=>Promise<void>)=>Promise<void>,busy:boolean,errors:ReactNode}){
 const [open,show]=useState(false)
 const [docs,setDocs]=useState<Version_Serialize[]>([])
 const [id,pick]=useState('')
 const [author,sign]=useState('')
 const [edits,set]=useState([blank()])
 const [hits,locate]=useState<{[index:number]:ParagraphHit[]}>({})
 const [result,report]=useState<RedlineResult>()
 const [parts,read]=useState<Segment[]>([]),[selectedText,selectText]=useState('')
 const dirty=open&&!result&&!!(author||edits.some(e=>e.expected||e.replacement||e.comment))
 useDirty(dirty)
 const local=files.filter(f=>/\.docx$/i.test(f.filename))
 const [history,historySet]=useState<CaseExport[]>([]),[saved,setSaved]=useState('')
 async function exportsForCase(){
   if(!matter)return
   const r=await commands.work({list_case_exports:matter})
   if(typeof r==='object'&&r.exports)historySet(r.exports)
 }
 function download(id:string,name:string){
   return <div className="bar"><Button disabled={busy} onClick={()=>act(async()=>{const hash=await commands.saveDeliveryCopy(id,name);if(hash){setSaved(id);await exportsForCase()}})}>另存独立副本</Button>
   {saved===id&&<Button onClick={()=>act(async()=>{await commands.revealCopy(id)})}>在 Finder 中显示</Button>}</div>
 }
 const doc=local.find(v=>v.file_id===id)||docs.find(v=>v.meta.version_id===id)
 async function paragraphs(after:number){
   if(!matter)return
   const r=await commands.work({case_segments:{matter_id:matter,file_id:id,after}})
   if(typeof r==='object'&&r.segments){read(r.segments);selectText('')}
 }
 function reset(){read([]);selectText('');set([blank()]);locate({});report(undefined)}
 function start(){
   show(true)
   void act(async()=>{
     await exportsForCase();const versions:Version_Serialize[]=[]
     let cursor:string|null=null
     do {
       const page=await commands.listKnowledgeVersions({cursor,limit:25})
       versions.push(...page.items.filter(v=>v.available&&/\.docx$/i.test(v.source_filename)))
       cursor=page.next_cursor
     }while(cursor)
     setDocs(versions)
     if(!id){if(local.length===1)pick(local[0].file_id);else if(!local.length&&versions.length===1)pick(versions[0].meta.version_id)}
   })
 }
 function change(i:number,fields:Partial<RedlineEdit>){
   report(undefined)
   set(old=>old.map((e,j)=>i===j?{...e,...fields}:e))
 }
 async function lookup(i:number,expected=edits[i].expected){
   const found=await commands.findDocxParagraphs({version_id:id,expected})
   locate(old=>({...old,[i]:found}))
   if(found.length!==1)change(i,{paragraph_index:-1,clause_path:''});if(found.length===1)change(i,{paragraph_index:found[0].paragraph_index,clause_path:found[0].clause_path})
 }
 async function submit(){
   report(undefined)
   const utc=new Date().toISOString()
   const plan={version_id:id,matter_id:matter,confirmed:edits.map((_,i)=>i),edits:edits.map(e=>({...e,author:author.trim(),comment:e.comment.trim(),utc}))}
   if(new TextEncoder().encode(JSON.stringify(plan)).length>65000)throw 'limit'
   report(await commands.exportDocxRedline(plan));await exportsForCase()
 }
 return <>
   <Button icon={<FileWordOutlined/>} onClick={start} disabled={busy}>导出 Word 红线稿</Button>
   <Drawer title="导出 Word 红线稿" open={open} width={610} destroyOnHidden onClose={()=>leave(()=>show(false),dirty)}
    styles={{footer:{background:'#fff',borderTop:'1px solid #d8dee8'},body:{overflowY:'auto'}}}
    footer={doc&&(     <div className="bar redline-summary"><span>已填妥 {edits.filter(valid).length} / {edits.length} 处</span><Button disabled={busy||edits.length>=100} onClick={()=>{set([...edits,blank()]);report(undefined)}}>添加修改</Button>
      <Button type="primary" loading={busy} disabled={!author.trim()||!edits.every(valid)} onClick={()=>act(submit)}>生成只读副本</Button></div>)}>
    <div className="fields preservation">{errors}
     <p className="time">保留对方修订与批注。仅生成只读副本和对照表，不会发送文件。</p>
     {!busy&&!docs.length&&!local.length&&<Alert type="info" message="请在案卷中挂载 DOCX 或选择知识库原件。"/>}
     <label>合同原件<Select aria-label="合同原件" placeholder="选择已导入的合同" showSearch optionFilterProp="label" disabled={busy}
       options={[...local.map(f=>({value:f.file_id,label:"案卷 · "+f.filename+" · V"+f.version_no})),...docs.map(v=>({value:v.meta.version_id,label:v.source_filename+' · 第 '+v.revision+' 版'+(v.superseded?'（已替代）':'')}))]}
       value={id||undefined} onChange={v=>leave(()=>{pick(v);reset()},dirty)}/></label>
     {!!history.length&&<details><summary>历次红线稿 · {history.length}</summary>{history.map(h=><div key={h.export_id}>{h.name} · {files.find(f=>f.file_id===h.case_file_id)?.filename||"知识库"} · 跳过 {h.skipped} 处{download(h.export_id,h.name)}</div>)}</details>}
     {doc&&<><details><summary>核对原件摘要</summary><code>{doc.blob_hash}</code></details>
     <label>法务作者<Input aria-label="法务作者" disabled={busy} value={author} maxLength={64} onChange={e=>{sign(e.target.value);report(undefined)}}/></label>
     {matter&&'file_id' in doc&&<details onToggle={event=>{if(event.currentTarget.open&&!parts.length)void act(()=>paragraphs(0))}}>
       <summary>从案卷原文选取文字</summary>
       <div className="source-list">{parts.map(p=><p key={p.ordinal} onMouseUp={event=>{
        const s=window.getSelection()
        selectText(s&&s.rangeCount&&event.currentTarget.contains(s.getRangeAt(0).commonAncestorContainer)?s.toString():'')
       }}>{p.body}</p>)}</div>
       <div className="bar"><Button disabled={busy||!parts.length||parts[0].ordinal===1} onClick={()=>act(()=>paragraphs(Math.max(0,parts[0].ordinal-11)))}>上一页</Button>
       <Button disabled={busy||!parts.length||parts.at(-1)?.ordinal===doc.segment_count} onClick={()=>act(()=>paragraphs(parts.at(-1)!.ordinal))}>下一页</Button>
       <Button disabled={!selectedText.trim()||busy||edits.length>=100} onClick={()=>{
        const last=edits.at(-1)!
        const i=last.expected||last.comment||last.replacement?edits.length:edits.length-1
        const excerpt=selectedText
        set([...edits.slice(0,i),{...blank(),expected:excerpt}]);selectText('')
        void act(()=>lookup(i,excerpt))
       }}>选文新增修改并定位</Button></div>
     </details>}
     {edits.map((e,i)=><Card size="small" title={'修改 '+(i+1)} key={i} extra={edits.length>1&&<Button type="link" disabled={busy} onClick={()=>{set(edits.filter((_,j)=>j!==i));locate({});report(undefined)}}>移除</Button>}>
      <div className="fields">
       <Select aria-label="修改方式" disabled={busy} value={e.kind} options={Object.entries(labels).map(([value,label])=>({value,label}))} onChange={kind=>change(i,{kind,replacement:''})}/>
       <label>原文片段<Input.TextArea rows={3} aria-label="原文片段" disabled={busy} value={e.expected} placeholder="粘贴可唯一识别的连续原文" onChange={ev=>{change(i,{expected:ev.target.value,clause_path:'',paragraph_index:-1});const next={...hits};delete next[i];locate(next)}}/></label>
       <div className="bar"><Button onClick={()=>act(()=>lookup(i))} disabled={busy||!e.expected.trim()}>定位原文</Button>
        <label>段落号<Input aria-label="段落号" type="number" min={1} max={25000} value={e.paragraph_index<0?'':e.paragraph_index+1} disabled
          onChange={ev=>change(i,{paragraph_index:Math.max(0,Number(ev.target.value)-1),clause_path:''})}/></label>
       </div>
       {(hits[i]?.length??0)>1&&<Alert className="chosen" type={e.paragraph_index<0?"warning":"info"} message={e.paragraph_index<0?"命中多段，请对照上下文点击唯一段落。":"已选第 "+(e.paragraph_index+1)+" 段，请核对下方高亮原文。"}/>}
       {hits[i]?.length===0&&<Alert type="warning" message="未找到原文，请核对文字及标点。"/>}
       {hits[i]?.map(h=><button className="paragraph-hit" type="button" disabled={busy} key={h.paragraph_index} aria-pressed={h.paragraph_index===e.paragraph_index}
         onClick={()=>change(i,{paragraph_index:h.paragraph_index,clause_path:h.clause_path})}>第 {h.paragraph_index+1} 段 · {h.clause_path}<br/>{h.excerpt}</button>)}
       {needsText(e)&&<label>建议文字<Input.TextArea rows={3} aria-label="建议文字" value={e.replacement} disabled={busy} onChange={ev=>change(i,{replacement:ev.target.value})}/></label>}
       <label>批注理由<Input.TextArea rows={3} aria-label="批注理由" disabled={busy} value={e.comment} onChange={ev=>change(i,{comment:ev.target.value})}/></label>
      </div>
     </Card>)}
</>}
     {result&&<div role="status">
      <Alert showIcon type={result.skipped_edits.length?'warning':'success'} message={'已写入 '+result.applied+' 处，跳过 '+result.skipped_edits.length+' 处'}
       description={result.skipped_edits.map(s=><div key={s.index}>修改 {s.index+1} · {s.reason}</div>)}/>
      <h3>{result.display_name}</h3><p>只读归档文件</p><code>{result.docx}<br/>{result.markdown}</code>
      {download(result.export_id,result.display_name)}
      <h3>对照表预览</h3><Button onClick={()=>act(()=>navigator.clipboard.writeText(edits.map((e,i)=>[i+1,e.clause_path,labels[e.kind],e.expected,e.replacement,e.comment,result.skipped_edits.find(s=>s.index===i)?.reason||"已写入"].join("\t")).join("\n")))}>复制纯文本对照表</Button>
      {edits.map((e,i)=>{
       const skip=result.skipped_edits.find(s=>s.index===i)
       return <div className="compare" key={i}>
        <Tag color={skip?'warning':'success'}>{skip?'已跳过':'已写入'}</Tag>
        {e.clause_path} 第 {e.paragraph_index+1} 段 · {labels[e.kind]}
        <p>{e.kind==='ReplaceText'||e.kind==='DeleteText'?<del>{e.expected}</del>:e.expected}
        {e.replacement&&<ins>{e.replacement}</ins>}</p>
        {e.comment&&<p className="time">批注　{e.comment}</p>}
        {skip&&<span>{skip.reason}</span>}
       </div>
      })}
      <details><summary>查看 Markdown 原文</summary><pre>{result.preview}</pre></details>
     </div>}
    </div>
   </Drawer>
 </>
}

export function Preservation({act,busy}:{act:(fn:()=>Promise<void>)=>Promise<void>,busy:boolean}){
 const [path,dest]=useState(''),[file,select]=useState(''),[pass,key]=useState('')
 const [records,list]=useState<BackupRecord_Serialize[]>([])
 const [saved,save]=useState<BackupRecord_Serialize>()
 const [drill,report]=useState<DrillReport>()
 const [folder,external]=useState(''),[proof,show]=useState<ProofReport>()
 const ready=new TextEncoder().encode(pass).length>=12&&pass.trim().length>0
 async function backup(create:boolean){
  const passphrase=pass
  key('');report(undefined);save(undefined)
  if(create){
   const record=await commands.createEncryptedBackup({path,passphrase})
   save(record);select(path?path.replace(/\/$/,'')+'/'+record.filename:record.filename)
  }else report(await commands.verifyEncryptedBackup({path:file,passphrase}))
  list(await commands.listBackupRecords())
 }
 async function check(create:boolean){
   show(undefined)
   show(await (create?commands.createLedgerCheckpoint(folder):commands.verifyLedgerCheckpoints(folder)))
 }
 return <div className="preservation fields">
  <Card size="small" title="加密备份与演练" extra={<Button type="link" disabled={busy} onClick={()=>act(async()=>list(await commands.listBackupRecords()))}>查看记录</Button>}>
    <div className="fields">
     <span className="time">托管目录保留最近 7 份。不含个人工作区或钥匙串。请另存恢复口令，丢失后无法找回。</span>
     <Input aria-label="备份目录" placeholder="输出目录绝对路径，留空由本机托管" disabled={busy} value={path} onChange={e=>dest(e.target.value)}/>
     <Input.Password autoComplete="new-password" aria-label="恢复口令" placeholder="恢复口令，至少 12 字节" disabled={busy} maxLength={256} value={pass} onChange={e=>key(e.target.value)}/>
     <Input aria-label="演练文件" disabled={busy} placeholder="演练文件绝对路径或托管文件名" value={file} onChange={e=>{select(e.target.value);report(undefined)}}/>
     <div className="bar"><Button type="primary" disabled={!ready||busy} onClick={()=>act(()=>backup(true))}>创建加密备份</Button>
     <Button disabled={!ready||!file||busy} onClick={()=>act(()=>backup(false))}>验证备份</Button></div>
     {saved&&<Alert type="success" message="备份已创建" description={saved.filename}/>}
     {drill&&<Alert type="success" message="恢复演练通过" description={'核验 '+drill.objects+' 个文件 · 账本序号 '+drill.head_seq+' · 用时 '+drill.rto_ms+' 毫秒'}/>}
     {!!records.length&&<details><summary>最近备份 · {records.length} 份</summary>{records.map(r=><p key={r.filename}><Tag>{r.verified_at_ms?'已演练':'未演练'}</Tag>{r.filename}
       {r.managed&&<Button size="small" type="link" onClick={()=>{select(r.filename);report(undefined)}}>选择演练</Button>}</p>)}</details>}
    </div>
  </Card>
  <Card size="small" title="外部账本检查点">
   <div className="fields">
    <span className="time">首次创建后自动补写，请使用独立可信目录。离线签名密钥只在本次引擎运行期间有效。</span>
    <Input aria-label="外部检查点目录" value={folder} disabled={busy} placeholder="外部专用目录绝对路径" onChange={e=>{external(e.target.value);show(undefined)}}/>
    <div className="bar"><Button disabled={!folder||busy} onClick={()=>act(()=>check(true))}>创建检查点</Button>
     <Button disabled={!folder||busy} onClick={()=>act(()=>check(false))}>核验外部账本</Button></div>
    {proof&&<><Alert type={proof.pending?'warning':'success'} message={'已核验 '+proof.verified+' 个检查点'} description={'最新序号 '+proof.latest_seq+' · 待补写 '+proof.pending+' 个'}/>
    <details><summary>签名公钥</summary><code>{proof.public_key_hex}</code></details></>}
   </div>
  </Card>
 </div>
}
