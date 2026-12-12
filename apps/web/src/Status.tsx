import { useEffect, useState } from 'react';
import { Alert, Button, Spin, Tag } from 'antd';
import {fmt} from './Desktop'
import { Workbench } from './Workbench';
import { commands, type Fault as ApiFault } from './bindings';

async function inspect() {
  const [health, vault, ledger] = await Promise.all([
    commands.health(), commands.vault(), commands.ledger(),
  ]);
  return { health, vault, ledger, time: fmt(Date.now()) };
}
type State = { kind: 'loading' } | { kind: 'error', fault: Fault } |
  ({ kind: 'ready' } & Awaited<ReturnType<typeof inspect>>);

export const messages: Record<Fault, string> = {
  rollback_detected:'检测到整库回滚，外部检查点领先。请保留现场，暂停交付并核查备份。',
  ledger_diverged:'账本与外部签名不一致。请保留现场并核查历史记录。',
  checkpoint_invalid:'检查点缺失、签名密钥或链不匹配。请核对独立目录和原签名公钥。',
  bad_backup:'备份验证失败。请核对恢复口令与文件完整性。',
  non_empty:'恢复目标必须是独立的空目录。',
  protected:'文档有保护锁，无法导出红线稿。',
  round_trip:'红线稿回读不一致，已停止发布。',
  auth_cancelled:'已取消本机认证，批准结果保留。',auth_failed:'本机认证失败，未交付。',spot_required:'该消息已超出同步窗口，请先核对原消息。',
  input: '请核对分类、日期、核验人和可用状态。参考资料不能作为正式依据。',
  conflict: '当前版本或状态已变化，请检查变更和前置行动。',
  encrypted: '无法导入加密文档。请先提供解密后的副本。',
  macro: '无法导入含宏的文档。', limit: '超过本机处理上限，请缩小范围后重试。',
  invalid_document: '文档损坏、为空或格式不受支持。', runtime: '分析中止，未采纳结果。',
  cassette_miss: '没有匹配的离线磁带。未调用外部服务。',
  no_evidence: '未找到已核验的现行依据，请检查检索词与效力。',
  ungrounded: '引用未通过原文或效力核验，未生成意见。',
  denied: '没有访问权限。请核对当前 macOS 用户和引擎目录权限。',
  unavailable: '无法连接本机引擎。请启动本机引擎，并在桌面应用中重试。',
  protocol: '客户端与引擎的协议不兼容。请检查两者版本。',
  ticket_expired:'清单已过期或已使用，请重新预览后确认。',timeout: '核对或分析超时，已保留输入。请检查结果后重新预览。',
  storage: '存储检查失败。请保留现有数据，检查磁盘和数据库状态。',
};

function Results({ state }: { state: Extract<State, { kind: 'ready' }> }) {
  const { health, vault, ledger } = state;
  const valid = ledger.first_invalid === null;
  const zones = vault.cas && vault.archive && vault.workspace;
  return <>
    <dl>
      <div><dt>本机引擎</dt><dd>v{health.version} · 数据库版本 {health.schema}</dd>
        <dd><Tag color={health.wal ? 'success' : 'error'}>{health.wal ? 'WAL 已启用' : 'WAL 异常'}</Tag></dd></div>
      <div><dt>保险库权限</dt><dd>原件库、定稿归档、个人工作区</dd>
        <dd><Tag color={zones ? 'success' : 'error'}>{zones ? '三区已检查' : '权限异常'}</Tag></dd></div>
      <div><dt>审计账本</dt><dd>{valid ? (ledger.checked === '0' ? '暂无审计记录' : '已核验 ' + ledger.checked + ' 条记录')
        : '第 ' + ledger.first_invalid + ' 条记录校验失败'}</dd>
        <dd><Tag color={!valid ? 'error' : ledger.checked === '0' ? 'default' : 'success'}>
          {!valid ? '需核查' : ledger.checked === '0' ? '空账本' : '哈希链一致'}</Tag></dd></div>
    </dl>
    {!valid && <Alert type="error" showIcon message="请保留原库及日志，核查异常记录后再继续使用。" />}
    <p className="time">本次检查完成于 {state.time}</p>
  </>;
}
export function Status() {
  const [attempt, setAttempt] = useState(0);
  const [state, setState] = useState<State>({ kind: 'loading' });
  useEffect(() => {
    let current = true;
    inspect().then(data => {
      if (current) setState({ kind: 'ready', ...data });
    }).catch((error: unknown) => {
      const fault = typeof error === 'string' && Object.hasOwn(messages, error) ? error as Fault : 'unavailable';
      if (current) setState({ kind: 'error', fault });
    });
    return () => { current = false; };
  }, [attempt]);
  useEffect(()=>{
    const lost=(e:Event)=>setState({kind:'error',fault:(e as CustomEvent<'denied'|'unavailable'>).detail})
    window.addEventListener('engine-disconnect',lost)
    return ()=>window.removeEventListener('engine-disconnect',lost)
  },[])
  const reset=()=>{setState({kind:'loading'});setAttempt(v=>v+1)};
  if(state.kind==='ready')return <Workbench invalid={state.ledger.first_invalid} live={state.health.live_runtime} status={<><Results state={state}/><Button onClick={reset}>重新检查</Button></>} disconnect={fault=>setState({kind:'error',fault})} messages={messages}/>;
  return <main><h1>法务工作台</h1>{state.kind==='loading'?<div className="loading"><Spin/> 正在检查本机引擎和账本…</div>:
    <><Alert type="error" showIcon message={messages[state.fault]}/><Button onClick={reset}>重新连接</Button></>}</main>
}

type Fault=Extract<ApiFault,string>
