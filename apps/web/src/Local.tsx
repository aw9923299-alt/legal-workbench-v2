import { useEffect, useState } from 'react';
import { Alert, Button, Drawer, Empty, Input, Popconfirm, Select, Tag } from 'antd';
import { commands, type Accounts, type Deadline_Serialize as Deadline, type Scope_Serialize as Scope,
  type ScopeState, type SourceRef, type Message } from './bindings';

type Actions = { act:(task:()=>Promise<void>)=>Promise<void>, busy:boolean };
const labels:Record<ScopeState,string> = { unapproved:'待批准', allowed:'已允许', paused:'已暂停', excluded:'已排除' };
const page = (cursor:string|null=null) => ({cursor,limit:25});

export function Deadlines({act,busy,owner,open}:Actions & {owner:(id:string)=>string,open:(id:string)=>void}) {
  const [rows,setRows]=useState<Deadline[]>([]);
  async function load() {
    const all: Deadline[]=[];
    let cursor:string|null=null;
    do {
      const result=await commands.listDeadlines(page(cursor));
      all.push(...result.items);
      cursor=result.next_cursor;
    }while(cursor);
    setRows(all);
  }
  useEffect(()=>{ void act(()=>load()); },[]);
  return <div className="panel">
    <div className="heading"><h2>硬期限</h2><Button disabled={busy} onClick={()=>act(()=>load())}>刷新期限</Button></div>
    <p className="time">上海时间 · 周末和节假日不顺延。到期前 72、24、2 小时和到期时提醒。</p>
    {rows.map(d=><div className={'row'+(d.overdue?' overdue':'')} key={d.id}>
      <div><strong>{d.title}　{d.due}</strong>　{d.acked&&<Tag>{d.legacy_ack?"待核实是否已履行":"已知悉"}</Tag>}{d.overdue?<Tag color="error">已逾期</Tag>:<Tag color="processing">未履行</Tag>}
        {d.missed&&<Tag color="warning">休眠期间错过提醒</Tag>}
        <Button type="link" onClick={()=>open(d.matter)}>{d.case_title||owner(d.matter)} · 第 {d.revision} 版</Button>
        {d.pre&&<span>节前或周末前预提醒　{d.pre}</span>}
      </div>
      {!d.acked&&<Popconfirm title="确认已知悉本版期限？" description="仅记录已阅，提醒和逾期状态保留。" okText="确认知悉" cancelText="取消"
        onConfirm={()=>act(async()=>{await commands.ackDeadline({id:d.id,revision:d.revision});await load()})}>
        <Button disabled={busy}>确认知悉</Button></Popconfirm>}
    </div>)}

    {!rows.length&&!busy&&<p className="time">暂无有效硬期限</p>}
  </div>;
}

export function Personal({act,busy,clear,select}:Actions & {clear:()=>void,select:(s:SourceRef,m:string,id?:string)=>void}) {
  const [accounts,setAccounts]=useState<Accounts>();
  const [rows,setRows]=useState<Scope[]>([]);
  const [cursor,setCursor]=useState<string|null>(null);
  const [days,setDays]=useState<Record<string,number>>({});
  const [scope,setScope]=useState<Scope>();
  const [messages,setMessages]=useState<Message[]>([]);
  const [more,setMore]=useState<string|null>(null);
  const [choices,choose]=useState<[string,string][]>([]),[explicit,pick]=useState<string>()
  const [matter,setMatter]=useState('');
  const [direct,setDirect]=useState('');
  const [chat,setChat]=useState('');
  const [name,setName]=useState('');
  const [url,setUrl]=useState('');
  const [redirect,setRedirect]=useState('');
  const [result,setResult]=useState('');
  function close() { setScope(undefined);setMessages([]);setMore(null);setMatter('');choose([]);pick(undefined); }
  async function load(next:string|null=null) {
    if (!next) {close();setRows([]);setCursor(null);setAccounts(undefined);setDays({});}
    const [a,p]=await Promise.all([commands.feishuStatus(),commands.listScopes(page(next))]);
    setAccounts(a);setRows(old=>next?[...old,...p.items]:p.items);setCursor(p.next_cursor);
  }
  useEffect(()=>{ void act(()=>load()); },[]);
  function change(s:Scope,state:ScopeState) {
    clear();
    return act(async()=>{await commands.setScope({id:s.id,state,version:s.version,days:days[s.id]??s.days});await load()});
  }
  async function inbox(s:Scope,next:string|null=null) {
    if(!next) setMessages([]);
    const data=await commands.listMessages({scope:s.id,page:page(next)});
    setScope(s);setMessages(old=>next?[...old,...data.items]:data.items);setMore(data.next_cursor);
  }
  return <div className="panel">
    <div className="heading"><h2>个人账号</h2><Button disabled={busy} onClick={()=>act(()=>load())}>刷新接入状态</Button></div>
    {accounts&&<Alert showIcon type={accounts.locked?'warning':'info'} message={accounts.locked?'钥匙串不可用，同步已暂停':
      accounts.mode==='offline'?'离线验证 · 仅使用合成会话，不连接飞书':accounts.mode==='personal'?'个人授权接入 · 交付另行核验':'未启用个人授权。请先配置本机引擎。'}/>}
    {accounts?.mode==='offline'&&<Button className="spaced" disabled={busy} onClick={()=>act(async()=>{await commands.discoverScopes('');await load()})}>发现合成会话</Button>}
    {accounts?.mode==='personal'&&<div className="bar"><Button disabled={busy||accounts.locked}
      onClick={()=>act(async()=>{setRedirect('');setUrl((await commands.startOauth()).url)})}>生成个人授权链接</Button></div>}
    {url&&<div className="fields"><label>复制链接到系统浏览器完成授权<Input readOnly value={url} onFocus={e=>e.target.select()}/></label>
      <label>粘贴授权后的完整回调地址<Input.Password autoComplete="off" value={redirect} onChange={e=>setRedirect(e.target.value)}/></label>
      <Button disabled={busy||!redirect} onClick={()=>act(async()=>{
        let params;
        try{params=new URL(redirect).searchParams}catch{throw 'input'}
        const code=params.get('code'),state=params.get('state');
        if(!state||!code)throw 'input';
        setRedirect('');setUrl('');await commands.finishOauth({state,code});await load();
      })}>完成接入</Button></div>}
    {accounts?.accounts.map(a=><div className="row" key={a.id}>
      <div><strong>个人账号 · {a.id.slice(-8)}</strong>　<Tag color={a.active?'success':'default'}>{a.active?'已接入':'已断连'}</Tag>
        <div className="time">授权代次 {a.generation} · 撤销计数 {a.fence}</div></div>
      {a.active?<><Button disabled={busy||accounts.locked} onClick={()=>act(async()=>{await commands.discoverScopes(a.id);await load()})}>发现会话</Button>
        <Button disabled={busy||accounts.locked} onClick={()=>{setDirect(a.id);setChat('');setName('')}}>登记单聊</Button>
        <Popconfirm title="断开此账号？"  description="停止同步，保留已立案证据，隐藏未立案缓存。" okText="确认断开" cancelText="取消"
          onConfirm={()=>act(async()=>{close();clear();setDirect('');setChat('');setName('');setRows([]);setAccounts(undefined);await commands.disconnect(a.id);await load()})}>
          <Button danger disabled={busy}>断开授权</Button></Popconfirm></>:
        <Popconfirm title="永久清理该账号的未立案缓存？" description="已关联的事项和审核证据继续保留。" okText="清理" cancelText="取消"
          onConfirm={()=>act(async()=>{const n=await commands.cleanCache(a.id);setResult('已清理 '+n+' 条未立案消息修订')})}>
          <Button danger disabled={busy}>清理已断连账号的未立案缓存</Button></Popconfirm>}
    </div>)}
    {result&&<p role="status">{result}</p>}
    {direct&&<div className="bar">
      <Input aria-label="已知单聊 ID" placeholder="已知单聊 ID · oc_" value={chat} onChange={e=>setChat(e.target.value)}/>
      <Input aria-label="本地会话名称" placeholder="本地会话名称" value={name} onChange={e=>setName(e.target.value)}/>
      <Button disabled={busy||!name.trim()||!chat.startsWith('oc_')} onClick={()=>act(async()=>{
        await commands.registerDirect({account:direct,chat_id:chat,name});setDirect('');setChat('');setName('');await load();
      })}>登记为待批准</Button>
      <Button onClick={()=>setDirect('')}>取消</Button>
    </div>}
    <h2>同步范围</h2>
    <p className="time">新会话只显示名称。批准后才读取消息，附件和云文档还需逐件授权分析。</p>
    {rows.map(s=><div className="row scopes" key={s.id}>
      <div><strong>{s.name}</strong>　<Tag color={s.state==='allowed'?'success':'default'}>{labels[s.state]}</Tag>
        <p className="time">{s.kind==='p2p'?'单聊':'群聊'} · {s.account.slice(-8)}{s.error&&' · 同步暂停或等待重试 '+s.error}</p></div>
      {s.state!=='allowed'?<>
        <Select aria-label="首次回溯窗口" value={days[s.id]??s.days} options={[7,30,90].map(value=>({label:value+' 天',value}))} onChange={v=>setDays({...days,[s.id]:v})}/>
        <Button type="primary" disabled={busy||accounts?.locked} onClick={()=>change(s,'allowed')}>允许同步</Button></>:<>
        <span>{s.days} 天</span><Button disabled={busy||accounts?.locked} onClick={()=>act(async()=>{await commands.syncScope(s.id);await inbox(s)})}>立即同步</Button>
        <Button disabled={busy} onClick={()=>act(()=>inbox(s))}>查看消息</Button>
        <Button disabled={busy} onClick={()=>change(s,'paused')}>暂停</Button></>}
      {s.state!=='excluded'&&<Button disabled={busy} onClick={()=>change(s,'excluded')}>排除</Button>}
    </div>)}
    {!rows.length&&!busy&&<Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="暂无可查看的会话"/>}
    {cursor&&<Button disabled={busy} onClick={()=>act(()=>load(cursor))}>加载更多会话</Button>}
    <Drawer open={!!scope} onClose={close} title={scope?.name} width={540} destroyOnHidden>
      <label>关联事项<Input value={matter} placeholder="输入事项名称" onChange={e=>{setMatter(e.target.value);choose([]);pick(undefined)}}/></label>{choices.length>0&&<Select aria-label="选择同名案卷" placeholder="同名事项，请选案" value={explicit} onChange={pick} options={choices.map(([value,label])=>({value,label:label+" · "+value.slice(-6)}))}/>}
      {messages.map(m=><div className="hit" key={m.source.message}>
        <p>{m.body}</p>
        {m.materials.map(file=><div className="row" key={String(file.document)+file.id}><div>{file.name} · {file.document?'云文档':'附件'}</div>
          <Button disabled={busy||!file.available} onClick={()=>act(async()=>{
            clear();await commands.authorizeMaterial({source:m.source,material:file,allow:!file.authorized});
            if(scope)await inbox(scope);
          })}>{!file.available?'未下载或无法提取':file.authorized?'撤销分析授权':'允许分析片段'}</Button></div>)}
        <Button disabled={busy||!matter.trim()} onClick={()=>act(async()=>{
          try{await commands.linkMatter({source:m.source,matter,matter_id:explicit});select(m.source,matter,explicit);close()}catch(e){if(typeof e==='object'&&e&&'ambiguous' in e&&Array.isArray(e.ambiguous)){choose(e.ambiguous);return}throw e}
        })}>关联事项并带入意见</Button>
      </div>)}
      {!messages.length&&!busy&&<Empty description="暂无可用消息"/>}
      {more&&scope&&<Button disabled={busy} onClick={()=>act(()=>inbox(scope,more))}>查看更多消息</Button>}
    </Drawer>
  </div>;
}
