import { useEffect, useState } from 'react';
import { Alert, Button, Spin, Tag } from 'antd';
import { commands, type Fault } from './bindings';

async function inspect() {
  const [health, vault, ledger] = await Promise.all([
    commands.health(), commands.vault(), commands.ledger(),
  ]);
  return { health, vault, ledger, time: new Date().toLocaleTimeString('zh-CN', { hour12: false }) };
}
type State = { kind: 'loading' } | { kind: 'error', fault: Fault } |
  ({ kind: 'ready' } & Awaited<ReturnType<typeof inspect>>);

const messages: Record<Fault, string> = {
  denied: '没有访问权限。请核对当前 macOS 用户和引擎目录权限。',
  unavailable: '无法连接本机引擎。请启动 lw-daemon，并在桌面应用中重试。',
  protocol: '客户端与引擎的协议不兼容。请检查两者版本。',
  timeout: '本机检查超时，请稍后重试。',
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
  return <main>
    <header><div><p className="product">法务工作台</p><h1>本机状态</h1></div>
      <Button type="primary" loading={state.kind === 'loading'}
        onClick={() => { setState({ kind: 'loading' }); setAttempt(value => value + 1); }}>
        {state.kind === 'error' ? '重新连接' : '重新检查'}
      </Button>
    </header>
    <section aria-live="polite" aria-busy={state.kind === 'loading'}>
      {state.kind === 'loading' && <div className="loading"><Spin size="small"/> 正在检查本机引擎和账本…</div>}
      {state.kind === 'error' && <Alert type="error" showIcon message={messages[state.fault]} />}
      {state.kind === 'ready' && <Results state={state}/>}
    </section>
    <footer>仅检查本机服务、目录权限和审计记录。飞书同步、AI 分析和外发均未启用。</footer>
  </main>;
}
