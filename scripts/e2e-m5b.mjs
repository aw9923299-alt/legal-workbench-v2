import {execFileSync} from 'node:child_process'
import {resolve} from 'node:path'
import {copyFileSync,mkdirSync,writeFileSync,readFileSync} from 'node:fs'
import { chromium } from 'playwright-core'
import {createConnection} from 'node:net'
import assert from 'node:assert/strict'
const root=process.env.LW_HOME
assert(root.includes('/.local/tmp/m5.'))
let dropped=null,peak=0, previews=[],saved=[]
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
 assert(bytes.length<=65536)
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
 await page.route('**/*',r=>r.request().url().startsWith('http://127.0.0.1:1431/')?r.continue():r.abort())
 await page.exposeFunction('ipc',async(cmd,p)=>{
  if(cmd==='choose_file')return ['synthetic-grant','原件.docx']
  if(cmd==='work'&&p.arg.attach_case_file){
   const a=p.arg.attach_case_file
   assert.equal(a.path,'synthetic-grant')
   assert(a.matter_id)
   a.path=resolve(root,'../原件.docx')
  }
  if(cmd==='dropped_file'){const f=dropped;dropped=null;return f}
  if(cmd==='work'&&p.arg.preview_intake?.channel==='email'){
   assert.equal(p.arg.preview_intake.content,'mail-grant')
   p.arg.preview_intake.content=resolve(root,'../local.eml')
  }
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
  assert.equal(await page.locator('input[type="date"],input[type="datetime-local"]').count(),0)
  assert.equal(await page.locator('button:visible').evaluateAll(a=>a.filter(x=>/^[一-龥] [一-龥]$/.test(x.innerText.trim())).length),0)
  await page.screenshot({path:'artifacts/ui-upgrade/after/m5b/'+key+'-'+width+'.png'})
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
 await page.goto('http://127.0.0.1:1431/')
 await wait('已逾期')
 await check('today')
 assert.equal(await page.locator('.cols').first().evaluate(x=>getComputedStyle(x).alignItems),'start')
 const closeDrawer=async()=>{await page.locator('.ant-drawer-close:visible').last().click();await page.waitForTimeout(350)}
 const redline=()=>page.getByText('导出 Word 红线稿',{exact:true}).first().click()
 const noFloat=async()=>assert.equal(await page.getByText('导出 Word 红线稿',{exact:true}).count(),0)
 await nav('收件')
 await wait('更多来件')
 await page.locator('main .bar button').first().click()
 await check('inbox')
 assert.equal(await page.locator('main .group-count').count(),6)
 assert.equal(await page.locator('main .group-count').first().innerText(),'500')
 await nav('事项')
 await wait('压力供应商120')
 await check('cases');await noFloat()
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
 assert(await button('已履行').evaluate(b=>b.classList.contains('ant-btn-primary')))
 assert(await button('改期').isVisible()&&await button('已知悉').isVisible())
 await click('更多期限操作');await wait('静默提醒');await wait('取消期限');await check('deadline-menu');await page.keyboard.press('Escape')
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
 assert(!/stress500|\bbulk\b/.test(await page.locator('.ant-modal-content:visible').innerText()))
 assert.equal(previews.at(-1).messages.length,1)
 await click('移出本次')
 await page.waitForFunction(()=>!document.querySelector('.ant-modal-content'))
 assert.equal(previews.at(-1).messages.length,0)
 assert.equal(await selected.isChecked(),false)
 assert.equal(await question.inputValue(),'责任上限')
 await click('下一页材料');await wait('上一页材料')
 await nav('复核与交付');await check('reviews');await noFloat()
 assert.equal(await page.locator('main .group-count').count(),6)
 await nav('知识与先例')
 await page.locator('main .panel .bar button').filter({hasText:'模板'}).first().click()
 await wait('第三页采购模板');await check('templates')
 const dir=root+'/vault/workspace/dropzone/制度批次'
 mkdirSync(dir,{mode:0o700})
 writeFileSync(dir+'/制度.md','# 合成制度\n仅在隔离工作区核验。')
 writeFileSync(dir+'/损坏.docx','not a word document')
 await click('导入资料')
 await page.getByText('批量导入目录',{exact:true}).click()
 await click('列出目录')
 await page.locator('[aria-label="知识目录"] .ant-select-selector').click()
 await page.locator('.ant-select-item-option-content').filter({hasText:'制度批次'}).click()
 await click('确认导入 2 件')
 await page.locator('.ant-tag-success').filter({hasText:'已入库'}).first().waitFor();await page.locator('.ant-tag-error').filter({hasText:'失败'}).first().waitFor()
 await check('import');await closeDrawer()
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
 const generate=page.locator('.ant-drawer-footer button').filter({hasText:'生成只读副本'})
 assert(await generate.isDisabled())
 await page.locator('.paragraph-hit').first().click()
 assert(await generate.isEnabled())
 const footer=async()=>assert(await page.locator('.ant-drawer-footer:visible').evaluate(el=>{
  const body=el.parentElement.querySelector('.ant-drawer-body')
  body.scrollTop=body.scrollHeight
  return body.getBoundingClientRect().bottom<=el.getBoundingClientRect().top+0.5&&getComputedStyle(el).backgroundColor==='rgb(255, 255, 255)'
 }))
 await footer();await check('redline')
 await generate.click()
 await wait('已写入 1 处')
 await click('保留草稿并关闭');await redline()
 await page.locator('.source-part p').nth(1).click()
 assert.equal(await page.getByLabel('段落号').inputValue(),'2')
 const line=page.locator('.source-part p').nth(1)
 await line.evaluate(p=>{
   const selection=window.getSelection(),r=document.createRange()
   const start=p.textContent.indexOf('责任上限')
   r.setStart(p.firstChild,start);r.setEnd(p.firstChild,start+9)
   selection.removeAllRanges();selection.addRange(r)
   p.dispatchEvent(new MouseEvent('mouseup',{bubbles:true}))
   selection.removeAllRanges()
 })
 assert.equal(await page.getByLabel('原文片段').inputValue(),'责任上限为全部价款')
 await wait('草稿已同步')
 await closeDrawer();await redline()
 assert.equal(await page.getByLabel('法务作者').inputValue(),'合成')
 assert.match(await page.getByLabel('原文片段').inputValue(),/责任上限为全部价款/)
 await footer();await check('draft-restored');await closeDrawer()
 execFileSync('python3',['-c',`import zipfile,sys
p=sys.argv[1]
with zipfile.ZipFile(p) as z: data={k:z.read(k) for k in z.namelist()}
with zipfile.ZipFile(p,'w') as z:
 for k,b in data.items():
  if k.endswith('.xml'): b=b.decode().replace('责任上限为全部价款','责任上限为当期价款').replace('另付管理费及附加费。','第九条 新增保修义务。').replace('原版本','回稿修订').replace('原批注','回稿批注').encode()
  z.writestr(k,b)`,path])
 await click('选择原件')
 await page.locator('[aria-label="文件版本归属"] .ant-select-selector').click()
 await page.locator('.ant-select-item-option-content').filter({hasText:'追加至'}).click()
 await click('确认入卷');await click('对比版本差异')
 await wait('仅看差异段');await wait('回稿批注')
 for(const kind of ['新增','删除','改动'])await page.locator('.compare .ant-tag').filter({hasText:kind}).first().waitFor()
 await check('version-diff');await closeDrawer()
 await click('新建事项');await page.getByRole('tab',{name:'粘贴微信'}).click()
 await page.getByLabel('微信原文').fill('王明 2026-12-12 08:00\n请看责任上限和付款时间\n> 引用一条')
 await click('解析微信记录');await wait('核对后再保存')
 await page.getByLabel('事项名称',{exact:true}).fill('责任上限 · 微信合同审核')
 await page.locator('.ant-modal-content:visible .ant-modal-close').click()
 await click('继续编辑')
 assert.equal(await page.getByLabel('事项名称',{exact:true}).inputValue(),'责任上限 · 微信合同审核')
 await check('wechat');await click('保存事项');await wait('未授权分析')
 await click('新建事项');await page.getByRole('tab',{name:/导入邮件/}).click()
 const payload=Buffer.from('合成文本合同约定按期支付。').toString('base64')
 const eml=['Subject: Local Review','From: Demo <test@example.invalid>','Date: Fri, 11 Dec 2026 10:12:00 +0800','MIME-Version: 1.0','Content-Type: multipart/mixed; boundary=local','','--local','Content-Type: text/plain; charset=UTF-8','','Test mail','--local','Content-Type: text/plain','Content-Disposition: attachment; filename="terms.txt"','Content-Transfer-Encoding: base64','',payload,'--local--',''].join('\r\n')
 writeFileSync(root+'/../local.eml',eml)
 await page.locator('.drop').dispatchEvent('drop');dropped=['mail-grant','local.eml']
 await wait('核对后再保存')
 assert.equal(await page.getByLabel('事项名称',{exact:true}).inputValue(),'Local Review')
 await wait('上海时间 2026-12-11 10:12');await check('mail');await click('保存事项');await wait('terms.txt')
 await page.waitForFunction(()=>document.querySelectorAll('main .row small').length>=2&&document.querySelector('main').innerText.includes('terms.txt'))
 assert.equal(await page.getByText(/段 · 未授权分析/).count(),2)
 await check('mail-private')
 const name='01-合作与采购合同审查规范.md'
 copyFileSync('fixtures/synthetic_corpus_v1/公司制度/'+name,root+'/vault/workspace/dropzone/'+name)
 const kb=await uds('import_dropzone_file',name)
 await uds('update_knowledge_metadata',{...kb.version.meta,pool:'verified_current',role:'formal',category:'company_policy',valid_from:'2024-01-01',verified_by:'人工核验'})
 await click('新建事项');await page.getByLabel('事项名称',{exact:true}).fill('合成演示')
 await click('保存事项');await page.locator('.summary h2').filter({hasText:'合成演示'}).waitFor()
 await question.fill('责任上限');await click('预览材料清单')
 await click('确认离线回放');await button('中止任务').waitFor()
 await check('running')
 await page.locator('.ant-drawer-close:visible').last().click()
 await nav('今日')
 await click('分析任务');await click('中止任务');await page.locator('.ant-drawer-body:visible .ant-tag').filter({hasText:'已中止'}).first().waitFor();await check('cancelled')
 await page.waitForTimeout(200)
 await click('保留原参数重新预览');await wait('外发材料清单预览')
 assert.equal(previews.at(-1).question.question,'责任上限')
 await click('确认离线回放');await button('直达意见').waitFor()
 await closeDrawer()
 copyFileSync(root+'/vault/workspace/dropzone/合成合同.docx',path)
 await click('选择原件');await click('确认入卷');await wait('查看原文')
 await click('分析任务');await click('直达意见')
 await click('载入至红线草稿');await wait('逐条确认合同修改')
 const picks=page.locator('.ant-modal-content:visible input[type=checkbox]')
 assert(await picks.count()>0)
 assert(await picks.first().evaluate(el=>getComputedStyle(el.closest('label')).display==='flex'))
 assert.equal(await picks.evaluateAll(a=>a.every(c=>!c.checked)),true)
 assert(await button('确认载入').isDisabled())
 await check('opt-in');await picks.first().check();await click('确认载入')
 await wait('已载入 1 条');await closeDrawer()
 await redline()
 assert.equal(await page.getByLabel('原文片段').inputValue(),'责任上限为全部价款')
 assert.equal(await page.getByLabel('段落号').inputValue(),'2')
 await page.getByLabel('法务作者').fill('合成')
 await generate.click();await wait('已写入 1 处')
 await footer();await check('reviewed-redline');await click('保留草稿并关闭')
 await page.keyboard.press('Meta+k')
 const query=page.getByLabel('搜索关键词')
 await query.fill('责任上限')
 await page.locator('.search-group').first().waitFor()
 const domains=await page.locator('.search-heading b').allInnerTexts()
 console.log('global',domains)
 assert.deepEqual(domains.map(v=>v.split(' · ')[0]),['事项','案卷原件','飞书来信','知识与先例','内部意见','复核与交付'])
 await check('global')
 await query.press('ArrowDown');await query.press('Enter');await wait('进入事项')
 await page.locator('.source-text mark').waitFor()
 await check('highlight');await click('进入事项')
 await page.locator('.ant-drawer-mask:visible').first().waitFor({state:'hidden'})
 await page.keyboard.press('Control+k');await query.fill('微信合同审核')
 await page.locator('.search-hit.active').waitFor();await query.press('Enter')
 await page.locator('.summary h2').filter({hasText:'微信合同审核'}).waitFor()
 await click('全部事项');await click('生成汇报');await click('本月')
 const start=await page.getByLabel('汇报开始日').inputValue(),end=await page.getByLabel('汇报结束日').inputValue()
 const count=(await all('list_cases',{filter:{...filter,start,end}},'cases')).length
 assert.equal(count,123)
 assert.equal(await page.getByLabel('汇报脱敏').getAttribute('aria-checked'),'true')
 await click('生成预览')
 const markdown=await page.locator('.summary-preview').textContent()
 assert(markdown.includes('新受理 '+count+' 件')&&markdown.includes('未响应 '+count+' 件')&&markdown.includes('红线导出 2 份'))
 assert(!/合成业务方|压力供应商|王明|合成演示|合同审核|Local Review/.test(markdown))
 await click('复制 Markdown');await wait('已复制 Markdown')
 assert.equal(await page.evaluate(()=>navigator.clipboard.readText()),markdown)
 await check('month-report')
 await click('另存为 .md');await wait('汇报已另存');assert.equal(saved.at(-1),markdown)
 console.log('M5B draft+diff+wechat+eml+cancel+retry+opt-in+export+six-domains+copy+save, monthly cohort',count)
 assert.deepEqual(errors,[])
 console.log(JSON.stringify({width,height,cases:120,letters:500,versions:75,peak,overflow:0,console_errors:0,D4:true,redline:true,batchImport:true,registerRows:[120,120]}))
} catch(e) {
 console.error(errors,(await page.locator('body').innerText().catch(()=>'')).slice(-620),e)
 await page.screenshot({path:'.local/m5-failure.png'})
 process.exitCode=1
}finally{await browser.close()}
