import {resolve} from 'node:path'
import {copyFileSync,mkdirSync,writeFileSync,readFileSync} from 'node:fs'
import { chromium } from 'playwright-core'
import {createConnection} from 'node:net'
import assert from 'node:assert/strict'
const root=process.env.LW_HOME
assert(root.includes('/.local/tmp/m5.'))
let peak=0, previews=[],saved=[]
const uds=(cmd,param)=>new Promise((yes,no)=>{
 const socket=createConnection(process.env.LW_HOME+'/engine.sock')
 let buf=Buffer.alloc(0)
 socket.on('error',no).on('data',b=>{
  buf=Buffer.concat([buf,b])
  if(buf.length>=4&&buf.length>=buf.readUInt32BE(0)+4){
   peak=Math.max(peak,buf.readUInt32BE(0));assert(peak<2097152);const v=JSON.parse(buf.subarray(4)).payload
   socket.end()
   if(v.error)no(Error(v.error))
   else yes(Object.values(v)[0])
  }
 })
 socket.on('connect',()=>{
 const bytes=Buffer.from(JSON.stringify({version:1,payload:param===undefined?cmd:{[cmd]:param}}))
 const header=Buffer.alloc(4)
 header.writeUInt32BE(bytes.length)
 socket.write(Buffer.concat([header,bytes]))
 })
})
const browser=await chromium.launch({executablePath:process.env.PW_BIN,headless:true,args:['--disable-background-networking']})
const width=+process.argv[2],height=({1440:900,1024:768,390:844})[width]
const page=await browser.newPage({viewport:{width,height},permissions:['clipboard-write','clipboard-read']})
page.setDefaultTimeout(15000)
const errors=[]
page.on('pageerror',e=>errors.push(e.message))
page.on('console',m=>{if(m.type()==='error')errors.push(m.text())})
try{
 await page.route('**/*',r=>r.request().url().startsWith('http://127.0.0.1:1429/')?r.continue():r.abort())
 await page.exposeFunction('ipc',async(cmd,p)=>{
  if(cmd==='choose_file')return ['synthetic-grant','原件.docx']
  if(cmd==='work'&&p.arg.attach_case_file){
   const a=p.arg.attach_case_file
   assert.equal(a.path,'synthetic-grant')
   assert.equal(a.matter_id,'bulk120')
   a.path=resolve(root,'../原件.docx')
  }
  if(cmd==='dropped_file')return null
  if(cmd==='save_delivery_copy'){
   const path=root+'/../'+p.name
   const result=await uds('work',{save_delivery_copy:{export_id:p.id,path}})
   saved.push(readFileSync(path,'utf8'))
   return result.id
  }
  if(cmd==='preview_codex_manifest')previews.push(p.arg)
  return uds(cmd,p?Object.values(p)[0]:undefined)
 })
 await page.addInitScript(()=>{window.__TAURI_INTERNALS__={invoke:(cmd,p)=>window.ipc(cmd,p)}})
 const nav=async label=>{
  if(width===390)await page.getByLabel('打开导航').click()
  await page.locator('nav:visible button').filter({hasText:label}).click()
 }
 const check=async key=>{
  await page.waitForTimeout(350)
  const widths=await page.evaluate(()=>[document.documentElement,...document.querySelectorAll('.ant-modal-content,.ant-drawer-body,main,.stack,main section:not([hidden]),.overdue')].map(el=>[el.scrollWidth,el.clientWidth]))
  await page.screenshot({path:'artifacts/ui-upgrade/after/m5/'+key+'-'+width+'.png'})
  console.log(width,key,JSON.stringify(widths[0]),'max_delta='+Math.max(...widths.map(([a,b])=>a-b)))
  assert(widths.every(([a,b])=>a<=b+1),key)
 }
 const button=s=>page.getByRole('button',{name:s,exact:true}).first()
 const wait=s=>page.getByText(s).first().waitFor()
 const click=s=>button(s).click()
 const all=async(key,arg,field)=>{
  let cursor='',rows=[]
  do{
   const r=(await uds('work',{[key]:{...arg,cursor}}))[field]
   rows.push(...r.items);cursor=r.next
  }while(cursor)
  return rows
 }
 const filter={state:'',risk:'',category:'',query:'',start:'',end:''}
 const ids=(await all('list_cases',{filter},'cases')).map(x=>x.id)
 assert.equal(ids.length,120);assert.equal(new Set(ids).size,120)
 const mail=await all('list_case_letters',{matter_id:'bulk120'},'letters')
 assert.equal(mail.length,500);assert.equal(new Set(mail.map(l=>l.message.source.message)).size,500)
 let cursor=null,versions=[]
 do{
 const r=await uds('list_knowledge_versions',{cursor,limit:25})
 versions.push(...r.items);cursor=r.next_cursor
 }while(cursor)
 assert.equal(versions.length,75);assert.equal(versions.findIndex(v=>v.title==='第三页采购模板'),60)
 await page.goto('http://127.0.0.1:1429/')
 await wait('已逾期')
 await check('today')
 await nav('收件')
 await wait('更多来件')
 await page.locator('main .bar button').first().click()
 await check('inbox')
 await nav('事项')
 await wait('压力供应商120')
 await check('cases')
 await page.getByText('脱敏',{exact:true}).click()
 for(const format of ['CSV','Markdown']){
  await click('导出 '+format)
  await wait('在 Finder 中显示')
  const raw=saved.at(-1)
  const rows=raw.split('\n').map(l=>l.match(/^["|](bulk\d+)["|]/)?.[1]).filter(Boolean)
  assert.deepEqual(rows,ids)
 }
 assert.equal(saved.length,2)
 await click('下一页事项');await wait('压力供应商100')
 await page.locator('main button.line').first().click()
 await wait('编辑资料');await click('全部事项');await wait('压力供应商100')
 await click('上一页事项');await wait('压力供应商120')
 await page.locator('main button.line').first().click()
 await wait('下一页材料')
 await check('case')
 const question=page.getByLabel('问题',{exact:true})
 await question.fill('责任上限')
 const selected=page.getByRole('checkbox',{name:'纳入本次分析'}).first()
 await selected.check()
 await page.getByLabel('行动内容').fill('复核')
 await click('新增行动')
 await wait('取消行动')
 assert(await selected.isChecked())
 assert.equal(await question.inputValue(),'责任上限')
 await click('预览材料清单')
 await wait('外发材料清单预览');await check('preview')
 assert.equal(previews.at(-1).messages.length,1)
 await click('移出本次')
 await page.waitForFunction(()=>!document.querySelector('.ant-modal-content'))
 assert.equal(previews.at(-1).messages.length,0)
 assert.equal(await selected.isChecked(),false)
 assert.equal(await question.inputValue(),'责任上限')
 await click('下一页材料');await wait('上一页材料')
 await nav('复核与交付');await check('reviews')
 await nav('知识与先例')
 await page.locator('main .panel .bar button').filter({hasText:'模板'}).first().click()
 await wait('第三页采购模板');await check('templates')
 const dir=root+'/vault/workspace/dropzone/制度批次'
 mkdirSync(dir,{mode:0o700})
 writeFileSync(dir+'/制度.md','# 合成制度\n仅在隔离工作区核验。')
 writeFileSync(dir+'/损坏.docx','not a word document')
 await page.getByText('批量导入目录',{exact:true}).click()
 await click('列出目录')
 await page.locator('[aria-label="知识目录"] .ant-select-selector').click()
 await page.locator('.ant-select-item-option-content').filter({hasText:'制度批次'}).click()
 await click('确认导入 2 件')
 await wait('制度.md · 已入库')
 await wait('损坏.docx · 未导入')
 await check('import')
 const path=root+'/../原件.docx'
 copyFileSync(root+'/vault/workspace/dropzone/合成合同.docx',path)

 await nav('事项')
 await wait('压力供应商120')
 await page.locator('main button.line').first().click()
 await click('选择原件');await click('确认入卷')
 await wait('查看原文')
 await page.getByText('导出 Word 红线稿',{exact:true}).first().click()
 await page.getByLabel('法务作者').fill('合成')
 await page.getByLabel('原文片段').fill('。')
 await page.getByLabel('建议文字').fill('，以验收为准。')
 await click('定位原文')
 await wait('命中多段')
 assert.equal(await page.getByLabel('段落号').inputValue(),'')
 const generate=page.locator('.ant-drawer-body button').filter({hasText:'生成只读副本'})
 assert(await generate.isDisabled())
 await page.locator('.paragraph-hit').first().click()
 assert(await generate.isEnabled())
 await check('redline')
 await generate.click()
 await wait('已写入 1 处')
 assert.deepEqual(errors,[])
 console.log(JSON.stringify({width,height,cases:120,letters:500,versions:75,peak,overflow:0,console_errors:0,D4:true,redline:true,batchImport:true,registerRows:[120,120]}))
} catch(e) {
 console.error(errors,(await page.locator('body').innerText().catch(()=>'')).slice(0,360),e)
 await page.screenshot({path:'.local/m5-failure.png'})
 process.exitCode=1
}finally{await browser.close()}
