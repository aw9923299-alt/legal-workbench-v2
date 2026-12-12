import type {Selection_Deserialize as Params} from './bindings'
import {Advice} from './Advice'
import {CalendarField,fatal} from './Desktop'
import { useEffect,useRef, useState, type ReactNode } from 'react';
import type {Impact, PageImage, Hit_Serialize as Hit} from './bindings';
import type { BatchItem as ImportedFile,Preview, SourceRef,SourceRange,Segment,FilePick } from './bindings';
import { Alert, Checkbox, Modal, Button, Drawer, Empty, Input, Select, Spin, Tabs, Tag } from 'antd';
import { commands, type Category, type Stage, type Fault as ApiFault, type Role, type AuthorityPool,
  type Version_Serialize as Version, type Metadata_Serialize as Metadata, type Matches_Serialize as Matches,
  type Change_Serialize as Change, type Span, type Excerpt_Serialize as Excerpt, type Detail,
  type Question, type Claim } from './bindings';

const categories: Record<Category, string> = {
  statute: '法律法规', company_policy: '公司制度', business_rule: '业务规则',
  contract_template: '合同模板', internal_precedent: '内部先例', unknown: '未分类',
};
const pools: Record<AuthorityPool, string> = {
  verified_current: '已核验现行', pending_lead: '待核线索', historical_only: '仅供历史回查',
};
const roles: Record<Role, string> = { formal: '正式依据', reference: '参考资料' };
const stages: Record<Stage, string> = {
  contract_review: '合同审查', dispute_complaint: '商事争议', ip_copyright: '知识产权',
  labor_employment: '劳动用工', legal_consultation: '法律咨询', legal_butler: '综合研判',
};
const options = (labels: Record<string,string>) =>
  Object.entries(labels).map(([value,label])=>({ value,label }));
const eligible = (c: Category) => ['statute','company_policy','business_rule'].includes(c);
function location(title:string,path:string) {
  return path.startsWith(title)?path:[title,path].filter(Boolean).join(' · ');
}
function StateTag({v}:{v:Version}) {
  const invalid = v.superseded || (v.meta.pool==='verified_current' && !v.current);
  return <Tag color={v.current?'success':invalid?'error':v.meta.pool==='pending_lead'?'warning':'default'}>
    {v.superseded?'已被替代':invalid?'非现行':pools[v.meta.pool]}</Tag>;
}
export function Highlight({text,spans}:{text:string,spans:Span[]}) {
  const bytes = new TextEncoder().encode(text);
  const decoder = new TextDecoder('utf-8',{fatal:true});
  const nodes:ReactNode[]=[];
  let start=0;
  try {
    for (const {byte_start:a,byte_end:b} of spans) {
      if (a<start || b<=a || b>bytes.length) return <>{text}</>;
      nodes.push(decoder.decode(bytes.subarray(start,a)),<mark key={a}>{decoder.decode(bytes.subarray(a,b))}</mark>);
      start=b;
    }
    nodes.push(decoder.decode(bytes.subarray(start)));
    return <>{nodes}</>;
  } catch { return <>{text}</>; }
}
function Review({v,save,busy}:{v:Version,save:(m:Metadata)=>void,busy:boolean}) {
  const [m,set]=useState(v.meta);
  const change=(patch:Partial<Metadata>)=>set(prev=>({...prev,...patch}));
  const locked=['contract_template','internal_precedent'].includes(v.meta.category);
  const verifying=m.pool==='verified_current';
  return <div className="fields">
    <strong>{v.title} · v{v.revision}</strong><code>SHA-256 · {v.blob_hash}</code>
    <label>资料分类<Select aria-label="资料分类" disabled={locked} value={m.category} options={options(categories)}
      onChange={category=>change(eligible(category)?{category}:{category,role:'reference',pool:'pending_lead'})}/></label>
    <label>用途<Select aria-label="用途" value={m.role} disabled={!eligible(m.category)} options={options(roles)}
      onChange={role=>change({role,pool:'pending_lead'})}/></label>
    <label>效力池<Select aria-label="效力池" value={m.pool} options={options(pools).map(o=>({...o,disabled:o.value==='verified_current'&&m.role!=='formal'}))}
      onChange={pool=>change({pool})}/></label>
    <label>生效日<CalendarField label="生效日" value={m.valid_from??''} change={v=>change({valid_from:v||null})}/></label>
    <label>失效日（当天起不再适用）<CalendarField label="失效日" value={m.valid_until??''} change={v=>change({valid_until:v||null})}/></label>
    <label>替代的旧版编号（可跨文件名）<Input disabled={!!v.meta.supersedes_version_id} value={m.supersedes_version_id??''} onChange={e=>change({supersedes_version_id:e.target.value.trim()||null})}/></label>
    <Checkbox checked={m.restricted} onChange={e=>change({restricted:e.target.checked})}>专案保密，禁止进入模型上下文</Checkbox>
    <label>核验人<Input value={m.verified_by??''} onChange={e=>change({verified_by:e.target.value||null})}/></label>
    {!eligible(m.category)&&<Alert type="info" message="此分类只能作参考，不能作为现行正式依据。"/>}
    <Button type="primary" loading={busy} disabled={verifying&&(!m.valid_from||!m.verified_by?.trim())}
      onClick={()=>save(m)}>{verifying?'确认已核验并设为现行':'保存元数据'}</Button>
  </div>;
}
const fieldLabels: Record<string,string> = {
  contract_summary:'合同摘要',timeline:'争议时间线',rights_objects:'权利客体',employment_relationship:'劳动关系',
  questions:'咨询问题',executive_summary:'综合摘要',clause_risks:'条款风险',proposed_changes:'修改建议',
  evidence_gaps:'证据缺口',parties:'当事人',commercial_terms:'商业条款',missing_terms:'缺失条款',
  fallback_positions:'备选方案',negotiation_points:'谈判要点',claims:'诉求',counterparty_positions:'对方立场',
  evidence:'证据',legal_arguments:'法律论证',defenses:'抗辩',risk_matrix:'风险评估',strategy:'策略',
  next_actions:'后续事项',rights_basis:'权利基础',authorization_chain:'授权链',infringement_elements:'侵权要件',
  discipline:'处分',termination:'解除',resignation:'辞职',compensation:'补偿',substantive_assessment:'实体审查',
  procedural_assessment:'程序审查',legal_relationships:'法律关系',agent_positions:'专业意见',conflicts:'分歧',
  resolution_needed:'待决事项',assumptions:'前提',draft_response:'答复草稿',
};
export function Product({d,open}:{d:Detail,open:(id:string)=>void}) {
  const o=d.opinion;
  const groups:[string,Claim[]][]=[['事实',o.facts],['问题',o.issues],['正式依据',o.formal_legal_basis],
    ['分析',o.analysis],['风险',o.risks],['处理建议',o.recommended_actions]];
  for (const g of o.specialist) groups.push([fieldLabels[g.field]??g.field,g.items]);
  return <article>
    <h2>{d.question.matter} · {d.question.question}</h2>
    <Tag color="blue">{d.replayed?'合成回放':'Codex 分析'}</Tag><Tag>内部意见</Tag>
    <Tag>置信度 {o.confidence_percent}%</Tag>
    <Tag color={d.archived?'success':'warning'}>{d.archived?'已只读归档':'待补归档'}</Tag>
    {d.citations.some(c=>!c.current)&&<Alert type="error" showIcon message="引用依据已失效或被替代，请重新核验后再使用。"/>}
    <details><summary>{d.coverage?'查看送审覆盖范围':'覆盖范围未知（旧稿）'}</summary>{d.coverage?.map(c=><p key={c.key}>{c.name}　{c.included}/{c.total} 段，{c.ranges?.map(x=>x.join('–')).join('、')||c.start+'–'+c.end} {c.excluded}</p>)}</details>
    <Advice d={d} open={open}/>
    {groups.map(([name,items],i)=><div key={i} className="finding"><strong>{name}</strong><div>
      {!items.length&&'未提供'}
      {items.map((item,j)=><p key={j}>{item.text} {item.source_refs.map(k=>k.startsWith('fact:')?<Tag key={k}>事实 · {d.coverage?.find(c=>c.key===k.split(':')[1])?.name} 第 {k.split(':')[2]} 段</Tag>:
        <Button type="link" size="small" key={k} onClick={()=>open(k)}>原文 {d.citations.findIndex(c=>c.chunk_id===k)+1}</Button>)}</p>)}
    </div></div>)}
    <div className="finding"><strong>缺失材料</strong><div>{o.missing_information.join('、')||'未列明'}</div></div>
    <h3>原文核验</h3>
    {d.citations.map((c,i)=><Button key={c.chunk_id} type="link" danger={!c.current} onClick={()=>open(c.chunk_id)}>
      {i+1}. {location(c.title,c.clause_path)}</Button>)}
    <p className="time">归档文件 · {d.archive_hash}.md</p>
  </article>;
}

export function PageView({page}:{page:PageImage}){
 return <div>{page.low_confidence&&<Alert showIcon type="warning" message="扫描质量低或为空白页，请对照原件核实"/>}
 <p>第 {page.page_index+1} 页 · {page.extraction_kind==='pdf_text'?'文字层':'扫描识别'}</p>
 <div className="sheet"><img alt="原件页图" src={'data:image/png;base64,'+page.png}/>
 {page.bboxes.map((b,i)=><i key={i} style={{left:(b.x??0)*100+'%',top:(b.y??0)*100+'%',width:(b.w??0)*100+'%',height:(b.h??0)*100+'%'}}/>)}</div></div>
}
export async function pageFor(id:string){
 const result=await commands.work({page:id});
 return typeof result==='object'?result.page:null
}
export function EvidenceDrawer({hit,excerpt,page,close}:{hit?:Hit,excerpt?:Excerpt,page?:PageImage|null,close:()=>void}){
 return <Drawer title="引用原文" width={610} open={!!excerpt||!!hit} onClose={close} destroyOnHidden zIndex={1400}>
 {hit&&<div className="fields"><strong>{location(hit.version.title,hit.clause_path)}</strong><StateTag v={hit.version}/>
 <div className="hit"><Highlight text={hit.text_content} spans={hit.highlights}/></div><code>SHA-256 · {hit.text_sha256}</code></div>}
       {excerpt&&<div className="fields">
        {!excerpt.citation.current&&<Alert type="error" showIcon message="该依据已失效或被替代，不可继续作为现行依据。"/>}
        <strong>{location(excerpt.citation.title,excerpt.citation.clause_path)}</strong>
        <div>引用时 · {pools[excerpt.citation.cited_pool]}<br/>当前 · {excerpt.citation.current?'已核验现行':excerpt.citation.current_pool==='verified_current'?'已过期或非现行':pools[excerpt.citation.current_pool]}</div>
        <div className="hit"><Highlight text={excerpt.text} spans={excerpt.highlights}/></div>
        <span>第 {excerpt.paragraph_index+1} 段 · 段落 {excerpt.paragraph_start}–{excerpt.paragraph_end} 字节<br/>引用块 {excerpt.byte_start}–{excerpt.byte_end} 字节</span>
        <code>引用块 SHA-256 · {excerpt.citation.text_sha256}</code>
      </div>}

 {page&&<PageView page={page}/>}</Drawer>
}
export function Workspace({resume,importing,closeImport,library,live,messages,disconnect,matter='',matterId,selected=[],picks=[],updateMessages,updatePicks,onOpen,refresh}:{
  resume?:Params,importing?:boolean,closeImport?:()=>void,library:boolean,live:boolean,messages:Record<Fault,string>,disconnect:(f:Fault)=>void,matter?:string,matterId?:string,selected?:SourceRef[],picks?:FilePick[],updateMessages?:(q:SourceRef[])=>void,updatePicks?:(q:FilePick[])=>void,onOpen:(id:string)=>void,refresh:()=>Promise<void>
}) {
 const [counts,total]=useState<[string,number][]>([])
 const [dir,choose]=useState(''),[folders,dirs]=useState<string[]>([]),[entries,files]=useState<string[]>([]),[results,done]=useState<ImportedFile[]>([])
 async function previewDir(sub:string){
  const r=await commands.work({preview_import_dir:sub})
  if(typeof r==='object'&&r.directory){if(sub)files(r.directory);else dirs(r.directory)}
 }
 const [group,setGroup]=useState('待核资料');
 const [hit,setHit]=useState<Hit>();
 const [page,setPage]=useState<PageImage|null>();
 const [warning,setWarning]=useState<Metadata>();
 const [uses,setUses]=useState<{version:string,items:Impact[]}>()
 const [impacts,setImpacts]=useState(0);
 useEffect(()=>{if(library) void act(list)},[library]);
  const [busy,setBusy]=useState(false);
  const [error,setError]=useState('');
  const [versions,setVersions]=useState<Version[]>([]);
  const [file,setFile]=useState('');
  const [query,setQuery]=useState('');
  const [date,setDate]=useState('');
  const [matches,setMatches]=useState<Matches>();
  const [edit,setEdit]=useState<Version>();
  const [change,setChange]=useState<Change>();
  const [question,setQuestion]=useState<Question>(resume?.question||{matter,stage:'contract_review',question:''});
  const [id,setId]=useState('');
  const [detail,setDetail]=useState<Detail>();
  const [excerpt,setExcerpt]=useState<Excerpt>();
  const [preview,setPreview]=useState<Preview>();

  const [ranges,setRanges]=useState<SourceRange[]>(resume?.ranges||[])
  useEffect(()=>{
   if(!resume)return
   setQuestion(resume.question);setRanges(resume.ranges||[])
   document.getElementById('analysis')?.scrollIntoView()
   if(!resume.supersedes_package_id)void act(async()=>setPreview(await commands.previewCodexManifest({...resume,replace_ticket:null})))
  },[resume])
  const [inspect,view]=useState<Segment[]>([])
  const [dirty,setDirty]=useState(false)
  const [source,setSource]=useState('')
  async function renew(next:SourceRange[],msgs=selected,files=picks){
    setPreview(undefined);view([]);setDirty(false);setRanges(next)
    setPreview(await commands.previewCodexManifest({supersedes_package_id:resume?.supersedes_package_id,matter_id:matterId,question:{...question,matter:matter||question.matter},messages:msgs,case_files:files,ranges:next,references:resume?.references||[],replace_ticket:preview?.ticket}))
  }
  async function readSource(key:string,after=0){
    if(!preview)return
    const r=await commands.work({inspect_manifest_source:{ticket:preview.ticket,key,after}})
    if(typeof r==='object'&&r.segments){view(r.segments);setSource(key)}
  }
  const [cursor,setCursor]=useState<string|null>(null);
  const pending=useRef(false);
  async function act(task:()=>Promise<void>) {
    if(pending.current) return;
    pending.current=true;setBusy(true);setError('');
    try { await task(); }
    catch(e) {
      if(typeof e==="object"&&e&&"ambiguous" in e){setError("存在同名事项，请从案卷进入后分析。");return}
      const critical=fatal(e)
      if(critical)disconnect(critical)
      else setError(messages[String(e) as Fault]||'操作未确认，已保留输入。请稍后重试。')
    } finally { pending.current=false;setBusy(false); }
  }
  async function list(next:string|null=null,selectedGroup=group) {
    if(!next){setUses(undefined);setVersions([]);setMatches(undefined);setCursor(null)}
    const p=await commands.listKnowledgeVersions({cursor:next,limit:25,group:selectedGroup});total(p.counts);
    setVersions(old=>next?[...old,...p.items]:p.items);setCursor(p.next_cursor)
  }
  async function changed(promise:Promise<Change>) {
    const result=await promise;
    setEdit(undefined);setChange(result);setDetail(undefined);setMatches(undefined);setExcerpt(undefined);
    await list();
  }
  function read(artifactId:string) {
    setId(artifactId);setDetail(undefined);
    void act(async()=>setDetail(await commands.getOpinionDetail(artifactId)));
  }
  const alert=error&&<Alert type="error" showIcon message={error}/>;
  const visible=versions
  const knowledge=<div className="panel">
    <h2>检索原文</h2>
    <div className="bar">
      <Input aria-label="检索词" placeholder="条款号或关键词" value={query} onChange={e=>{setQuery(e.target.value);setMatches(undefined)}}/>
      <CalendarField label="历史适用日" value={date} change={v=>{setDate(v);setMatches(undefined)}}/>
      <Button type="primary" disabled={busy||!query.trim()} onClick={()=>act(async()=>setMatches(await commands.searchKnowledge({query,historical_as_of:date||null,token_budget:4096})))}>检索</Button>
    </div>
    <p className="time">{date?'历史适用日 · '+date+'，同时列出现行结果':'留空日期仅查现行依据与待核线索'}</p>
    {matches&&(['verified_current','pending_leads','historical_matches'] as const).map((k,i)=>
      k==='historical_matches'&&!matches.historical_as_of?null:<div key={k}>
      <h3>{['现行正式依据','待核线索 · 仅供提示','历史回查 · 不作当前依据'][i]} · {matches[k].length}</h3>
      {matches[k].map(h=><div className="hit" key={h.chunk_id}><StateTag v={h.version}/>
        <strong>{location(h.version.title,h.clause_path)}</strong>
        <p className="time">有效期 {h.version.meta.valid_from||'未定'} 至 {h.version.meta.valid_until||'未定'} · 原文 {h.byte_start}–{h.byte_end} 字节 · {h.sources.length} 个来源</p>
        <Highlight text={h.text_content} spans={h.highlights}/><Button type="link" onClick={()=>act(async()=>{setPage(await pageFor(h.chunk_id));setHit(h)})}>核验原段</Button></div>)}</div>)}
<h2>资料库</h2>
    <div className="bar">{['现行有效','待核资料','模板','内部先例','历史废止'].map(g=><Button key={g} type={group===g?'primary':'text'} disabled={busy} onClick={()=>{setGroup(g);void act(()=>list(null,g))}}><span>{g}</span><span className="group-count">{counts.find(([label])=>g===label)?.[1]||0}</span></Button>)}</div>
    <Button size="small" onClick={()=>act(list)}>刷新列表</Button>
    <Drawer open={importing} width={530} title="导入资料" onClose={closeImport}>{alert}
    <p className="time">将 MD、TXT、DOCX、PDF、PNG、JPG 或 HEIC 放入 vault/workspace/dropzone/，输入完整文件名。新版本默认待核。</p>
    <div className="bar">
      <Input aria-label="文件名" value={file} onChange={e=>setFile(e.target.value)} placeholder="例如 01-合作与采购合同审查规范.md"/>
      <Button type="primary" disabled={!file.trim()||busy} onClick={()=>act(()=>changed(commands.importDropzoneFile(file)))}>导入文件</Button>

    </div>
    <details><summary>批量导入目录</summary><p>选择 dropzone 下的一级目录，预览后按文件导入。不递归，单件失败可重试。</p>
    <div className="bar"><Button onClick={()=>act(()=>previewDir(''))}>列出目录</Button>
    <Select aria-label="知识目录" value={dir||undefined} placeholder="选择目录" options={folders.map(value=>({value,label:value}))} onChange={sub=>{choose(sub);done([]);files([]);void act(()=>previewDir(sub))}}/>
    <Button disabled={!dir||!entries.length||busy} onClick={()=>act(async()=>{done(await commands.importDir(dir));await list()})}>确认导入 {entries.length} 件</Button></div>
    {results.length?results.map(r=><p key={r.filename}>{r.filename}　<Tag color={r.error?'error':'success'}>{r.error?'失败':'已入库'}</Tag>{r.error&&'检查格式或权限后重试'}</p>):entries.map(s=><p key={s}>{s}</p>)}</details>
    </Drawer>
    {change&&<Alert type={change.impacted.length?'warning':'success'} showIcon message={
      <>{change.version.title} · 已保存，关联 {change.impacted.length} 份内部意见
        {change.impacted.map(i=><Button type="link" key={i.artifact_id} onClick={()=>onOpen(i.package_id)}>复核 {i.artifact_id.slice(3,11)}</Button>)}</>}/>}
    {!visible.length&&!busy&&<Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="暂无知识版本"/>}
    <div className="versions">{visible.map(v=><div className="row" key={v.meta.version_id}>
      <div><strong>{v.title}</strong>{v.low_confidence&&<Alert type="warning" message="扫描质量低或为空白页，请对照原件核实"/>}{v.meta.restricted&&<Tag color="warning">限本机</Tag>}<details><summary>版本编号</summary><code>{v.meta.version_id}</code></details><div className="time">{categories[v.meta.category]} · {roles[v.meta.role]} · v{v.revision} · {v.meta.valid_from||'未定'} 至 {v.meta.valid_until||'未定'}</div></div>
      <StateTag v={v}/>
      <Button disabled={busy} onClick={()=>act(async()=>{
       const r=await commands.work({impacts:v.meta.version_id})
       if(typeof r==='object'&&r.impacts)setUses({version:v.meta.version_id,items:r.impacts})
      })}>查看引用</Button>
      {uses?.version===v.meta.version_id&&<div>{uses.items.length===0?'暂无关联意见':uses.items.map((item,i)=><Button key={item.package_id} type="link" onClick={()=>onOpen(item.package_id)}>关联意见 {i+1}</Button>)}</div>}
      <Button disabled={busy||v.superseded} onClick={()=>{setError('');setEdit(v)}}>核验</Button>
    </div>)}</div>
    {cursor&&<Button disabled={busy} onClick={()=>act(()=>list(cursor))}>加载更多版本</Button>}
  </div>;
  const opinion=<div className="panel">
    <Alert showIcon type={live?'warning':'info'} message={live?'外部 Codex 已启用。核对清单并确认后才会发送材料。':'离线回放仅匹配冻结样例。核验 01 号制度后可试用「合成演示」和「责任上限」。'}/>
    <h2 id="analysis">生成内部意见</h2>{resume?.supersedes_package_id&&<Alert showIcon message="正在续审。请先核对并选择补充材料，重新预览后确认。"/>}
    {selected.map(s=><Tag key={s.scope+s.message}>消息 {s.message} · 修订 {s.revision}</Tag>)}
    <div className="bar">
      <Select aria-label="场景" options={options(stages)} value={question.stage} onChange={stage=>setQuestion({...question,stage})}/>
      <Input aria-label="事项" disabled={!!matter} placeholder="事项" value={matter||question.matter} onChange={e=>setQuestion({...question,matter:e.target.value})}/>
      <Input aria-label="问题" placeholder="问题或关键词" value={question.question} onChange={e=>setQuestion({...question,question:e.target.value})}/>
      <Button type="primary" disabled={busy||!question.question.trim()||!question.matter.trim()} onClick={()=>act(async()=>{
        setDetail(undefined);
        await renew(ranges);
      })}>预览材料清单</Button>
    </div>
    <div className="bar"><Input aria-label="意见编号" placeholder="已有意见编号" value={id} onChange={e=>setId(e.target.value)}/>
      <Button disabled={busy||!id.trim()} onClick={()=>read(id)}>打开意见</Button></div>
    {detail&&<Button onClick={()=>onOpen(detail.package_id)}>查看复核与派生外发稿</Button>}
    {detail&&<Product d={detail} open={chunk=>act(async()=>{
      const e=await commands.getCitationExcerpt(detail.artifact_id,chunk);setPage(await pageFor(chunk));setExcerpt(e);
      if(!e.citation.current)setDetail(await commands.getOpinionDetail(detail.artifact_id));
    })}/>}
  </div>;
  return <>
    {!edit&&alert}
    {!library&&busy&&<Alert message="正在核对材料或生成意见，请勿重复提交。"/>}
    <Spin spinning={busy} delay={150}>{library?knowledge:opinion}</Spin>
    <Modal title="外发材料清单预览" styles={{footer:{borderTop:"1px solid #d8dee8",paddingTop:16}}} open={!!preview} width={740} okButtonProps={{disabled:!!preview?.blocked||dirty}} destroyOnHidden cancelText="取消" onCancel={()=>setPreview(undefined)}
      okText={preview?.live?'确认并发送至 Codex':'确认离线回放'} confirmLoading={busy}
      onOk={()=>act(async()=>{
        if(!preview||preview.blocked||dirty)return;
        setPreview(undefined);await commands.confirmOpinion(preview.ticket);
        window.dispatchEvent(new Event('analysis-started'));await refresh();
      })}>
      {preview&&<div className="fields">
        <Alert type={preview.live?'warning':'info'} showIcon message={preview.live?'确认后将向外部 Codex 发送以下材料。':'本次只读取离线磁带，不发送任何材料。'}/>
        <div><strong>{question.matter} · {stages[question.stage]}</strong><p>{question.question}</p></div>
        <div>消息 {preview.message_count} 条 · 上下文 {preview.bytes} 字节 · 估算 {preview.tokens} Token</div>
        {alert}{preview.blocked&&<Alert type="error" message={preview.blocked}/>}
        {preview.coverage.map(c=>{
         const r=ranges.find(x=>x.key===c.key)
         const other=ranges.filter(x=>x.key!==c.key)
         const range=r??{key:c.key,start:1,end:c.total,omit:false}
         const slices=r?ranges.filter(v=>v.key===c.key):[range]
         const setSlices=(rows:SourceRange[])=>{setDirty(true);setRanges([...other,...rows])}
         const gaps:string[]=[]
         let at=1
         for(const [a,b] of c.ranges??(c.included?[[c.start,c.end]]:[])){if(at<a)gaps.push(at+'–'+(a-1));at=b+1}
         if(at<=c.total)gaps.push(at+'–'+c.total)
         const missing=gaps.join('、')
         return <div className="hit" key={c.key}><strong>{c.name}</strong>{c.parent_key&&<small>来自消息 {preview.coverage.find(v=>v.key===c.parent_key)?.name}</small>}
          {c.message?<p>飞书来信 · 修订 {c.message.revision}　{c.summary}</p>:<p>{c.included}/{c.total} 段（{c.total?Math.floor(c.included*100/c.total):0}%）　未覆盖 {missing||'无'}　{c.excluded}</p>}
          <div className="bar">
          {c.total>0&&(!c.excluded||c.excluded.includes('预算')||r?.omit)&&<>
          <Button disabled={busy} onClick={()=>act(()=>readSource(c.key))}>逐段检查</Button>
          {!c.message&&<>
          {slices.map((v,i)=><div className="bar ranges" key={i}>{(['start','end'] as const).map(k=><label key={k}>{k==='start'?'起段':'止段'}<Input type="number" min={1} max={c.total} value={v[k]||''} onChange={e=>setSlices(slices.map((s,j)=>j===i?{...s,[k]:Number(e.target.value),omit:false}:s))}/></label>)}
          {slices.length>1&&<Button onClick={()=>setSlices(slices.filter((_,j)=>j!==i))}>移除区间</Button>}</div>)}
          <Button disabled={slices.at(-1)!.end>=c.total} onClick={()=>setSlices([...slices,{...range,start:slices.at(-1)!.end+1,end:c.total,omit:false}])}>添加区间</Button>
          <Button disabled={busy||slices.some((v,i)=>v.start<1||v.end<v.start||v.end>c.total||i>0&&slices[i-1].end>=v.start)} onClick={()=>act(()=>renew([...other,...slices.map(v=>({...v,omit:false}))]))}>指定范围并重新预览</Button>
          <Button disabled={busy} onClick={()=>act(()=>renew(other))}>恢复全文</Button></>}</>}
          <Button disabled={busy} onClick={()=>act(async()=>{
           if(c.message){const msgs=selected.filter(s=>s.message!==c.message?.message||s.scope!==c.message.scope||s.revision!==c.message.revision);const children=new Set(preview.coverage.filter(v=>v.parent_key===c.key).map(v=>v.key))
             updateMessages?.(msgs);await renew(other.filter(v=>!children.has(v.key)),msgs)}
           else if(picks.some(p=>p.file_id===c.key)){const files=picks.filter(p=>p.file_id!==c.key);updatePicks?.(files);await renew(other,selected,files)}
           else await renew([...other,{...range,omit:true}])
          })}>移出本次</Button></div>
          {source===c.key&&inspect.length>0&&<>{inspect.map(x=><p key={x.ordinal}>第 {x.ordinal} 段 · {x.locator}　{x.body}</p>)}
          <Button disabled={busy||inspect[0].ordinal===1} onClick={()=>act(()=>readSource(c.key,Math.max(0,inspect[0].ordinal-11)))}>上十段</Button>
          <Button disabled={busy||inspect.at(-1)?.ordinal===c.total} onClick={()=>act(()=>readSource(c.key,inspect.at(-1)?.ordinal))}>下十段</Button></>}
         </div>})}
        <div><strong>已授权附件及参考材料</strong><p>{preview.files.join('、')||'无'}</p></div>
        <div><strong>现行制度版本</strong>{preview.versions.map(v=><p key={v}>{v}</p>)}</div>
        <div><strong>已拦截</strong><p>{preview.excluded.join('、')||'无'}</p></div>
        <span className="time">本次确认在两分钟内有效。材料或权限变化后需重新预览。</span>
      </div>}
    </Modal>
    <Drawer title="核验知识版本" width={420} open={!!edit} onClose={()=>setEdit(undefined)} destroyOnHidden>
      {alert}{edit&&<Review v={edit} busy={busy} save={m=>act(async()=>{
 const ids=[m.version_id,...(m.supersedes_version_id?[m.supersedes_version_id]:[])];
 const all=await Promise.all(ids.map(impacts=>commands.work({impacts})));
 const affected=new Set(all.flatMap(r=>typeof r==='object'?r.impacts?.map(i=>i.package_id)??[]:[]));
 if(affected.size){setImpacts(affected.size);setWarning(m)}else await changed(commands.updateKnowledgeMetadata(m));
 })}/>}
    </Drawer>
    <Modal open={!!warning} title="引用影响确认" zIndex={1300} onCancel={()=>setWarning(undefined)} okText="确认变更" onOk={()=>act(async()=>{if(warning){await changed(commands.updateKnowledgeMetadata(warning));setWarning(undefined)}})}>可能影响 {impacts} 份内部意见，需重新核验。</Modal>
    <EvidenceDrawer excerpt={excerpt} hit={hit} page={page} close={()=>{setHit(undefined);setExcerpt(undefined);setPage(undefined)}}/>
  </>
}

type Fault=Extract<ApiFault,string>
