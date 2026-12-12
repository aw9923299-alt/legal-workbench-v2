// @vitest-environment jsdom
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { commands } from './bindings';
import { Status } from './Status';

vi.mock('./bindings', () => ({ commands: { health: vi.fn(), vault: vi.fn(), ledger: vi.fn() } }));
beforeEach(() => {
  vi.mocked(commands.health).mockResolvedValue({ version: 'test', schema: 1, wal: true });
  vi.mocked(commands.vault).mockResolvedValue({ cas: true, workspace: true, archive: true });
  vi.mocked(commands.ledger).mockResolvedValue({ checked: '42', first_invalid: null });
});
afterEach(() => { cleanup(); vi.resetAllMocks(); });
test('clears previous status on a denied refresh and retries', async () => {
  render(<Status/>);
  expect(screen.getByText(/正在检查/)).toBeTruthy();
  await screen.findByText('已核验 42 条记录');
  vi.mocked(commands.vault).mockRejectedValueOnce('denied');
  fireEvent.click(screen.getByRole('button', { name: '重新检查' }));
  expect(screen.queryByText(/42 条/)).toBeNull();
  await screen.findByText(/没有访问权限/);
  expect(screen.queryByText(/vtest/)).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: '重新连接' }));
  await screen.findByText('哈希链一致');
});
test('empty and corrupt ledgers cannot appear verified', async () => {
  vi.mocked(commands.ledger).mockResolvedValueOnce({ checked: '0', first_invalid: null })
    .mockResolvedValueOnce({ checked: '4', first_invalid: '5' });
  render(<Status/>);
  await screen.findByText('空账本');
  fireEvent.click(screen.getByRole('button', { name: '重新检查' }));
  await screen.findByText('第 5 条记录校验失败');
  expect(screen.queryByText('哈希链一致')).toBeNull();
});
test('transport exceptions never leak native error text', async () => {
  vi.mocked(commands.health).mockRejectedValueOnce(new Error('private path'));
  render(<Status/>);
  await screen.findByText(/无法连接/);
  expect(screen.queryByText(/private path/)).toBeNull();
});
