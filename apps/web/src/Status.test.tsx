// @vitest-environment jsdom
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { commands } from './bindings';
import { Status } from './Status';

vi.mock('./bindings', () => ({ commands: {
  listBackupRecords:vi.fn(),createEncryptedBackup:vi.fn(),verifyEncryptedBackup:vi.fn(),createLedgerCheckpoint:vi.fn(),verifyLedgerCheckpoints:vi.fn(),
  getOpinionDetail: vi.fn(), getCitationExcerpt: vi.fn(), listKnowledgeVersions: vi.fn(),
  feishuStatus:vi.fn(),listScopes:vi.fn(),listDeadlines:vi.fn(),previewCodexManifest:vi.fn(),confirmOpinion:vi.fn(),
  work:vi.fn(),health: vi.fn(), vault: vi.fn(), ledger: vi.fn(),
 } }));
// jsdom has no pseudo-element layout. Keep its real style resolution for elements.
const getStyle=window.getComputedStyle.bind(window);
const desk={cases:[{id:'case',title:'合成案',info:{title:'合成案',source_channel:'local',counterparty:'',requester:'',summary:'',category:'',risk_level:''},intake_at:null,updated_at:null,version:1,state:'open',progress:'初始',next:'',due:null}],reviews:[],proposals:[],api:false,inbox_counts:[],review_counts:[]};
const baseline:typeof commands.work=async w=>w==='desk'?{desk}:{inbox:{items:[],next:''}};
beforeEach(() => {
  vi.mocked(commands.work).mockImplementation(baseline);
  vi.mocked(commands.listDeadlines).mockResolvedValue({items:[],next_cursor:null});
  vi.mocked(commands.feishuStatus).mockResolvedValue({accounts:[],mode:'offline',locked:false});
  vi.mocked(commands.listScopes).mockResolvedValue({items:[],next_cursor:null});
  vi.spyOn(window,'getComputedStyle').mockImplementation(element=>getStyle(element));
  vi.mocked(commands.health).mockResolvedValue({ version: 'test', schema: 5, wal: true, live_runtime: false });
  vi.mocked(commands.vault).mockResolvedValue({ cas: true, workspace: true, archive: true });
  vi.mocked(commands.ledger).mockResolvedValue({ checked: '42', first_invalid: null });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.resetAllMocks(); });
test('clears previous status on a denied refresh and retries', async () => {
  render(<Status/>);
  expect(screen.getByText(/正在检查/)).toBeTruthy();
  fireEvent.click(await screen.findByText('设置与诊断'));
  await screen.findByText('已核验 42 条记录');
  vi.mocked(commands.vault).mockRejectedValueOnce('denied');
  fireEvent.click(screen.getByRole('button', { name: '重新检查' }));
  expect(screen.queryByText(/42 条/)).toBeNull();
  await screen.findByText(/没有访问权限/);
  expect(screen.queryByText(/vtest/)).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: '重新连接' }));
  fireEvent.click(await screen.findByText('设置与诊断'));
  await screen.findByText('哈希链一致');
});
test('empty and corrupt ledgers cannot appear verified', async () => {
  vi.mocked(commands.ledger).mockResolvedValueOnce({ checked: '0', first_invalid: null })
    .mockResolvedValueOnce({ checked: '4', first_invalid: '5' });
  render(<Status/>);
  fireEvent.click(await screen.findByText('设置与诊断'));
  await screen.findByText('空账本');
  fireEvent.click(screen.getByRole('button', { name: '重新检查' }));
  fireEvent.click(await screen.findByText('设置与诊断'));
  await screen.findByText('第 5 条记录校验失败');
  expect(screen.getByText(/审计账本第 5 条校验异常/)).toBeTruthy();
  expect(screen.queryByText('哈希链一致')).toBeNull();
});
test('transport exceptions never leak native error text', async () => {
  vi.mocked(commands.health).mockRejectedValueOnce(new Error('private path'));
  render(<Status/>);
  await screen.findByText(/无法连接/);
  expect(screen.queryByText(/private path/)).toBeNull();
});

test('clears knowledge and blocks the old view on denied refresh', async () => {
  vi.mocked(commands.listKnowledgeVersions).mockResolvedValueOnce({counts:[],next_cursor:null,items:[{
    low_confidence:false,title:'敏感合成标题',revision:1,source_filename:'a.md',blob_hash:'test',available:true,
    superseded:false,series:'one',weight:0,current:false,meta:{version_id:'v',restricted:false,supersedes_version_id:null,expected_revision:1,
    category:'unknown',role:'reference',pool:'pending_lead',valid_from:null,valid_until:null,verified_by:null},
  }]}).mockRejectedValueOnce('denied');
  render(<Status/>);
  fireEvent.click(await screen.findByText('知识与先例'));
  await screen.findByText('敏感合成标题');
  fireEvent.click(screen.getByText('刷新列表'));
  await screen.findByText(/没有访问权限/);
  expect(screen.queryByText('敏感合成标题')).toBeNull();
  expect(screen.queryByText('复核与交付')).toBeNull();
});
test('UTF-8 byte ranges after emoji and Chinese never split characters', async () => {
  const {Highlight}=await import('./Workspace');
  const {container,rerender}=render(<Highlight text="中🍐责任上限。" spans={[{byte_start:7,byte_end:19}]}/>);
  expect(container.querySelector('mark')?.textContent).toBe('责任上限');
  rerender(<Highlight text="中🍐责任上限。" spans={[{byte_start:5,byte_end:19}]}/>);
  expect(container.querySelector('mark')).toBeNull();
  expect(container.textContent).toBe('中🍐责任上限。');
});
test('retired sources show warnings and a rejected excerpt clears the opinion', async () => {
  const citation = {chunk_id:'v.1',version_id:'v',title:'失效资料',clause_path:'第八条',text_sha256:'abc',
    current:false,cited_pool:'verified_current',current_pool:'historical_only'} as const;
  const claim={text:'合成内部判断',source_refs:['v.1']};
  vi.mocked(commands.getOpinionDetail).mockResolvedValue({coverage:null,
    artifact_id:'a',package_id:'p',run_id:'r',question:{stage:'contract_review',matter:'合成案',question:'上限'},
    opinion:{facts:[claim],issues:[],formal_legal_basis:[],analysis:[],risks:[],recommended_actions:[],
      missing_information:['合同附件'],confidence_percent:50,specialist:[]},
    citations:[citation],archive_hash:'digest',archived:true,replayed:true,
  });
  vi.mocked(commands.getCitationExcerpt).mockRejectedValueOnce('unavailable');
  render(<Status/>);
  fireEvent.click(await screen.findByText('事项'));
  fireEvent.change(screen.getByLabelText('意见编号'),{target:{value:'a'}});
  fireEvent.click(screen.getByText('打开意见'));
  await screen.findByText(/引用依据已失效/);
  expect(screen.getByText('合同附件')).toBeTruthy();
  fireEvent.click(screen.getByText('原文 1'));
  await screen.findByText(/无法连接本机引擎/);
  expect(screen.queryByText(/合成内部判断/)).toBeNull();
});
test('an expired preview keeps the active case and question',async()=>{
  vi.mocked(commands.previewCodexManifest).mockResolvedValue({coverage:[],blocked:null,
    ticket:'expired',live:false,bytes:230,tokens:58,message_count:0,files:[],versions:[],excluded:[]})
  vi.mocked(commands.confirmOpinion).mockRejectedValueOnce('ticket_expired')
  render(<Status/>)
  fireEvent.click(await screen.findByText('事项'))
  fireEvent.change(screen.getByLabelText('事项'),{target:{value:'本地合同'}})
  fireEvent.change(screen.getByLabelText('问题'),{target:{value:'保证金'}})
  fireEvent.click(screen.getByText('预览材料清单'))
  fireEvent.click(await screen.findByText('确认离线回放'))
  await screen.findByText(/清单已过期/)
  expect((screen.getByLabelText('问题') as HTMLInputElement).value).toBe('保证金')
})
test('no agent execution before preview confirmation and denied access clears the workspace', async()=>{
  vi.mocked(commands.previewCodexManifest).mockResolvedValue({coverage:[],blocked:null,
    ticket:'opaque',live:false,bytes:230,tokens:58,message_count:0,files:['获准.txt'],
    versions:['模拟制度 · v1'],excluded:['拦截.txt · 未逐件授权']
  });
  vi.mocked(commands.confirmOpinion).mockRejectedValueOnce('denied');
  render(<Status/>);
  fireEvent.click(await screen.findByText('事项'));
  fireEvent.change(screen.getByLabelText('事项'),{target:{value:'合成演示'}});
  fireEvent.change(screen.getByLabelText('问题'),{target:{value:'责任上限'}});
  fireEvent.click(screen.getByText('预览材料清单'));
  await screen.findByText('外发材料清单预览');
  expect(screen.getByText(/拦截.txt/)).toBeTruthy();
  expect(screen.getByText(/获准.txt/)).toBeTruthy();
  expect(commands.confirmOpinion).not.toHaveBeenCalled();
  fireEvent.click(screen.getByText('确认离线回放'));
  await screen.findByText(/没有访问权限/);
  expect(commands.confirmOpinion).toHaveBeenCalledWith('opaque');
  expect(screen.queryByText(/获准.txt/)).toBeNull();
});
test('discovered scope is inert until approved and disappears on lost connection',async()=>{
  vi.mocked(commands.feishuStatus).mockResolvedValueOnce({accounts:[],mode:'offline',locked:false}).mockRejectedValueOnce('unavailable');
  vi.mocked(commands.listScopes).mockResolvedValue({items:[{name:'合成私聊',kind:'p2p',account:'account',id:'scope',days:7,version:1,state:'unapproved',error:null}],next_cursor:null});
  render(<Status/>);
  fireEvent.click(await screen.findByText('设置与诊断'));
  await screen.findByText('合成私聊');
  expect(screen.getByText('待批准')).toBeTruthy();
  expect(screen.queryByText('立即同步')).toBeNull();
  fireEvent.click(screen.getByText('刷新接入状态'));
  await screen.findByText(/无法连接/);
  expect(screen.queryByText('合成私聊')).toBeNull();
});
test('hard deadline list keeps overdue and missed labels when paging',async()=>{
  vi.mocked(commands.listDeadlines).mockResolvedValueOnce({
    items:[{id:'a',title:'合成',case_title:'合成',legacy_ack:false,matter:'合成',revision:1,due:'2026-12-12 14:00',pre:'2026-12-11 09:30',overdue:true,missed:true,acked:false}],next_cursor:'page-2'
  }).mockResolvedValueOnce({items:[],next_cursor:null});
  render(<Status/>);

  await screen.findByText('已逾期');
  expect(screen.getByText(/2026-12-11 09:30/)).toBeTruthy();

  expect(commands.listDeadlines).toHaveBeenLastCalledWith({cursor:'page-2',limit:25});
  expect(screen.getByText('休眠期间错过提醒')).toBeTruthy();
});

import type { Card_Serialize as ReviewCard,Packet_Serialize as Packet,Desk_Serialize as Desk } from './bindings'
import {PageView} from './Workspace'

const recipient={name:'测试收件人',tail:'8136',kind:'group',conversation:'chat8136',target_type:'reply',source:{scope:'s',message:'msg',revision:1}}
const external:ReviewCard={internal:false,id:'r',matter:'case',title:'外发案例',artifact:'a',version:1,comm:null,mode:null,derived:null,target:recipient,state:'',decision:''}
function arrange(card:ReviewCard,props:Partial<Packet>={}){
 const packet:Packet={successor:false,copy:null,dispatched_at:null,archive:false,auth_method:null,card,original:'原正文',digest:'sha',body:'原正文',reason:'',actor:'self',at:'1',source:null,valid:true,old:false,note:'',...props}
 vi.mocked(commands.work).mockImplementation(async w=>{
  if(w==='desk')return {desk:{...desk,reviews:[card]}}
  if(typeof w==='object'&&w.packet)return {packet}
  if(typeof w==='object'&&w.case)return {case:{item:null,files:[],actions:[],letters:[{message:{source:recipient.source,body:'测试原文',materials:[]},target:recipient,status:'processed',old:false,at:'1',matter:'case'}]}}
  return baseline(w)
 })
}
test('internal review never exposes delivery actions',async()=>{
 arrange({...external,internal:true,target:null})
 render(<Status/>)
 fireEvent.click(await screen.findByText('外发案例'))
 await screen.findByText('转为外发稿')
 expect(screen.queryByText('确认手动交付')).toBeNull()
 expect(screen.queryByText('确认飞书发送')).toBeNull()
})
test('edited internal opinion prefills only the human final text',async()=>{
 arrange({...external,internal:true,target:null,decision:'edited'},{body:'人工定稿',original:'原始建议'})
 render(<Status/>)
 fireEvent.click(await screen.findByText('复核与交付'))
 fireEvent.change(screen.getByLabelText('复核编号'),{target:{value:'r'}})
 fireEvent.click(screen.getByText('打开复核包'))
 fireEvent.click(await screen.findByText('转为外发稿'))
 expect((await screen.findByLabelText('外发正文') as HTMLTextAreaElement).value).toBe('人工定稿')
})
test('empty edited reply cannot fall back to the original',async()=>{
 arrange(external)
 render(<Status/>)
 fireEvent.click(await screen.findByText('外发案例'))
 fireEvent.click(await screen.findByText('修改正文'))
 fireEvent.change(screen.getByLabelText('决定说明'),{target:{value:'已修改'}})
 fireEvent.change(screen.getByLabelText('修改定稿'),{target:{value:'  '}})
 expect((screen.getByText('改后通过').closest('button') as HTMLButtonElement).disabled).toBe(true)
 expect(screen.queryByText('原样通过')).toBeNull()
})
test('approved edits reopen frozen with the target in view',async()=>{
 arrange({...external,decision:'edited'},{body:'批准定稿',reason:'校正'})
 render(<Status/>)
 fireEvent.click(await screen.findByText('外发案例'))
 await screen.findByText('批准定稿')
 expect(screen.getAllByText(/测试收件人.*8136/).length).toBeGreaterThan(0)
 expect(screen.queryByLabelText('修改定稿')).toBeNull()
 expect(screen.queryByText('修改正文')).toBeNull()
})
test('cancel clears selected target and text on reopen',async()=>{
 arrange(external)
 render(<Status/>)
 fireEvent.click(await screen.findByText('事项'))
 fireEvent.click(await screen.findByText('合成案'))
 fireEvent.click(await screen.findByText('起草对外回复'))
 fireEvent.mouseDown((await screen.findByRole('combobox',{name:'唯一收件目标'})).closest('.ant-select-selector')!)
 fireEvent.click(await screen.findByText(/8136.*测试原文/))
 fireEvent.change(screen.getByLabelText('外发正文'),{target:{value:'旧回复'}})
 fireEvent.click(screen.getByRole('button',{name:/取\s*消/}))
 await screen.findByText('放弃未保存的修改？',{selector:'.ant-modal-confirm-title'})
 expect(screen.getByDisplayValue('旧回复')).toBeTruthy()
 fireEvent.click(screen.getByText('放弃并离开'))
 await vi.waitFor(()=>expect(screen.queryByLabelText('外发正文')).toBeNull())
 fireEvent.click(screen.getByText('起草对外回复'))
 expect((await screen.findByLabelText('外发正文') as HTMLTextAreaElement).value).toBe('')
 expect(screen.queryByText('测试收件人 · 群聊 · 尾号 8136')).toBeNull()
},15000)
for(const op of ['rebuild','close'])test('409 preserves changed text and allows '+op,async()=>{
 const d:Desk={...desk,proposals:[{id:'p',matter:'case',version:1,base:1,changes:{progress:'原进展',next:'待修改'}}]}
 vi.mocked(commands.work).mockImplementation(async w=>{
  if(w==='desk')return {desk:d}
  if(typeof w==='object'&&w.proposal){if(w.proposal.choice==='approve')throw 'conflict';return {id:'new'}}
  return baseline(w)
 })
 render(<Status/>)
 fireEvent.click(await screen.findByText(/原进展 · 待修改/))
 fireEvent.change(await screen.findByLabelText('进展'),{target:{value:'输入保留'}})
 fireEvent.click(screen.getByText('确认变更'))
 await screen.findByText(/事项版本已变化/)
 expect(screen.getByDisplayValue('输入保留')).toBeTruthy()
 fireEvent.click(screen.getByText(op==='close'?'关闭过时建议':'基于最新事项重建'))
 expect(commands.work).toHaveBeenCalledWith({proposal:{choice:op,id:'p',version:1,changes:{progress:'输入保留',next:'待修改'}}})
})
for(const err of [403,401,'unavailable'])test('desk purges active drawer on '+err,async()=>{
 arrange(external)
 render(<Status/>)
 fireEvent.click(await screen.findByText('外发案例'))
 await screen.findByText('原正文')
 vi.mocked(commands.work).mockRejectedValueOnce(err)
 fireEvent.click(screen.getByText('原样通过'))
 await screen.findByText(/没有访问权限|无法连接/)
 expect(screen.queryByText('原正文')).toBeNull()
 expect(screen.queryByText('外发案例')).toBeNull()
})
test('OCR page warning and normalized overlay',()=>{
 const {container}=render(<PageView page={{page_index:1,low_confidence:true,extraction_kind:'vision_ocr',png:'test',bboxes:[{x:.1,y:.2,w:.6,h:.1}]}}/>)
 expect(screen.getByText(/扫描质量低/)).toBeTruthy()
 expect((container.querySelector('.sheet i') as HTMLElement).style.top).toBe('20%')
})
test('390px navigation drawer opens and closes',async()=>{
 vi.spyOn(window,'innerWidth','get').mockReturnValue(390)
 render(<Status/>)
 fireEvent.click(await screen.findByLabelText('打开导航'))
 await screen.findByText('导航')
 fireEvent.click(screen.getAllByText('事项').at(-1)!)
 await screen.findByText('全部事项')
 expect(screen.queryByText('导航')).toBeNull()
})

test('binding a later-page slot keeps the open letter and current cursor',async()=>{
 const source=recipient.source
 const slot={id:'b',name:'扫描.pdf',version:1,authorized:false,document:false,available:false}
 const letter={message:{source,body:'后页原文',materials:[slot]},target:recipient,at:'1',old:false,matter:null,status:'attention'}
 vi.mocked(commands.work).mockImplementation(async w=>{
  if(typeof w==='object'){
   if(w.inbox?.filter==='attention')return {inbox:w.inbox.cursor?{items:[letter],next:'last'}:{items:[],next:'later'}}
   if(w.bind)return 'done'
   if(w.letter)return {letter:{...letter,status:'pending',message:{...letter.message,materials:[{...slot,available:true}]}}}
  }
  return baseline(w)
 })
 render(<Status/>)
 fireEvent.click(await screen.findByText('收件'))
 fireEvent.click(await screen.findByText('需介入'))
 fireEvent.click(await screen.findByText('更多来件'))
 fireEvent.click(await screen.findByText('后页原文'))
 fireEvent.change(await screen.findByLabelText('本地附件名'),{target:{value:'手动.pdf'}})
 fireEvent.click(screen.getByText('绑定本地文件'))
 await screen.findByText('允许分析片段')
 expect(screen.getByText('后页原文')).toBeTruthy()
 expect(screen.getByText('更多来件')).toBeTruthy()
 expect(commands.work).toHaveBeenLastCalledWith({letter:source})
})

test('backup clears passphrase before awaiting and removes the whole drawer on denial', async()=>{
  vi.mocked(commands.createEncryptedBackup).mockRejectedValueOnce('denied')
  render(<Status/>)
  fireEvent.click(await screen.findByText('设置与诊断'))
  const pass=await screen.findByLabelText('恢复口令') as HTMLInputElement
  fireEvent.change(pass,{target:{value:'offline-only-synthetic'}})
  fireEvent.click(screen.getByText('创建加密备份'))
  expect(pass.value).toBe('')
  await screen.findByText(/没有访问权限/)
  expect(screen.queryByLabelText('恢复口令')).toBeNull()
})
test('checkpoint divergence stays visible without reporting success',async()=>{
  vi.mocked(commands.verifyLedgerCheckpoints).mockRejectedValueOnce('ledger_diverged')
  render(<Status/>)
  fireEvent.click(await screen.findByText('设置与诊断'))
  fireEvent.change(await screen.findByLabelText('外部检查点目录'),{target:{value:'/synthetic'}})
  fireEvent.click(screen.getByText('核验外部账本'))
  expect((await screen.findAllByText(/账本与外部签名不一致/)).length).toBeGreaterThan(0)
  expect(screen.queryByText(/个检查点/)).toBeNull()
})
test('Shanghai midnight and error classes do not depend on the device clock',async()=>{
 const {fmt,shanghai,fatal}=await import('./Desktop')
 expect(fmt(shanghai('2026-12-13T00:00'))).toBe('2026-12-13 00:00')
 expect(shanghai('2026-12-13T00:00')).toBe(String(Date.UTC(2026,11,12,16)))
 expect(['timeout','ticket_expired','input','protocol','14031'].map(fatal)).toEqual(Array(5).fill(undefined))
 expect(fatal(403)).toBe('denied')
})
