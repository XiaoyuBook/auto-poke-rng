// @vitest-environment jsdom
// Regression: optional static features were hidden behind a "+配置组" dialog, so a
// player could not find 逃跑续搜 next to the non-shiny outcome, could not tell a
// selected-but-unconfigured feature from one that would run, and could not see the
// stop control while viewing another game.
import React from 'react';
import { afterEach, expect, test, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { createRequire } from 'node:module';
import { AutomationWorkspace } from '../src/components/AutomationWorkspace';
import { defaultBdspProfile } from '../src/bdspProfile';
import { newBlinkConfig } from '../src/blink';
const { defaults } = createRequire(import.meta.url)('../electron/automation-store.cjs');
HTMLDialogElement.prototype.showModal ||= function () { this.open = true; };
HTMLDialogElement.prototype.close ||= function () { this.open = false; };
afterEach(() => { cleanup(); delete window.desktop; localStorage.clear(); });

function fixture() {
  const config = defaults();
  const snapshot = { config, staticGroups: { activeId: 'default', items: [{ id: 'default', name: '默认流程', config: structuredClone(config.static) }] }, profiles: {}, logs: [], runs: [], logging: true, error: '', state: { status: 'idle', revision: 0, progress: null, message: '等待开始' } };
  const listeners = new Set();
  const api = { getState: vi.fn(async () => snapshot), onState: vi.fn(listener => { listeners.add(listener); return () => listeners.delete(listener); }),
    save: vi.fn(async ({ values }) => { snapshot.config.static = structuredClone(values); return structuredClone(snapshot); }),
    check: vi.fn(async () => ({ ready: true, checks: [] })), start: vi.fn(), stop: vi.fn(async () => {}), clearLogs: vi.fn(), setLogging: vi.fn(),
    delayEstimate: vi.fn(async ({ config: delay }) => ({ value: delay.baseline_delay, effective_strategy: delay.strategy, valid_round_count: 0, candidate_count: 0, used_fallback: false, sample_statuses: [], used_round_numbers: [] })), delay: vi.fn(async () => snapshot) };
  const files = [{ path: '珍钻复刻/逃跑/逃跑.txt', category: '逃跑脚本' }, { path: '珍钻复刻/反查/反查.txt', category: '反查脚本' }];
  window.desktop = { automation: api, scripts: { list: vi.fn(async () => ({ files, folders: [], warnings: [] })) } };
  const emit = state => act(() => { for (const listener of listeners) listener({ ...snapshot, state }); });
  return { api, snapshot, emit };
}
const renderStatic = () => render(<AutomationWorkspace kind="static" profile={defaultBdspProfile} blinkConfig={newBlinkConfig()} blinkConfigs={[]} openLogs={() => {}} />);

test('逃跑续搜 is found in the non-shiny step and shows missing, active and retained states', async () => {
  const { api } = fixture();
  renderStatic();
  // The first render waits for getState/scripts; allow for a loaded parallel test run.
  const outcome = await screen.findByRole('region', { name: '未出闪后' }, { timeout: 5000 });
  const row = within(outcome).getByRole('region', { name: '逃跑续搜' });
  expect(within(row).getByText('未开启')).toBeTruthy();
  fireEvent.click(within(row).getByRole('switch', { name: '启用逃跑续搜' }));
  expect(within(row).getByText('缺少逃跑脚本 · 本轮不执行')).toBeTruthy();
  expect(within(outcome).getByText(/缺少逃跑脚本，跳过/)).toBeTruthy();
  expect(within(screen.getByRole('complementary', { name: '开始条件' })).getByText('缺少逃跑脚本，本轮不会执行')).toBeTruthy();
  const script = within(row).getByLabelText('逃跑脚本');
  fireEvent.focus(script);
  await waitFor(() => expect(script.querySelector('option[value="珍钻复刻/逃跑/逃跑.txt"]')).toBeTruthy());
  fireEvent.change(script, { target: { value: '珍钻复刻/逃跑/逃跑.txt' } });
  expect(within(row).getByText('开始后会启用')).toBeTruthy();
  expect(within(screen.getByRole('region', { name: '本轮会执行' })).getByText(/仍有更晚候选时逃跑续搜 → 结束运行/)).toBeTruthy();
  fireEvent.click(within(row).getByRole('switch', { name: '启用逃跑续搜' }));
  expect(within(row).getByText('已保留：逃跑/逃跑.txt。重新开启后继续使用。')).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: '保存配置' }));
  await waitFor(() => expect(api.save).toHaveBeenCalledWith(expect.objectContaining({ values: expect.objectContaining({ scripts: expect.objectContaining({ escape: '珍钻复刻/逃跑/逃跑.txt' }), features: expect.objectContaining({ escape: { added: false, enabled: false } }) }) })));
  await waitFor(() => expect(screen.getByText('已保存')).toBeTruthy());
  fireEvent.click(within(row).getByRole('switch', { name: '启用逃跑续搜' }));
  expect((within(row).getByLabelText('逃跑脚本')).value).toBe('珍钻复刻/逃跑/逃跑.txt');
  expect(within(row).getByText('开始后会启用')).toBeTruthy();
});

test('readiness locates a missing feature setting and the run view states what this run uses', async () => {
  const { snapshot, emit } = fixture();
  renderStatic();
  fireEvent.click(await screen.findByRole('switch', { name: '启用逃跑续搜' }, { timeout: 5000 }));
  fireEvent.click(screen.getByRole('button', { name: '定位逃跑续搜' }));
  // Locating jumps straight to the missing script picker, not just the section.
  await waitFor(() => expect(document.activeElement?.getAttribute('aria-label')).toBe('逃跑脚本'));
  snapshot.config.static.features.escape = { added: true, enabled: true };
  snapshot.config.static.scripts.escape = '珍钻复刻/逃跑/逃跑.txt';
  emit({ revision: 2, status: 'running', kind: 'static', runId: 'r1', message: '捕获中', progress: { phase: '捕获Seed', loop_index: 1, seed_text: '', log_message: '' } });
  const tab = await screen.findByRole('tab', { name: /运行/ });
  expect(tab.getAttribute('aria-selected')).toBe('true');
  const plan = screen.getByRole('region', { name: '本次运行设置' });
  expect(within(plan).getByText('本次运行会使用')).toBeTruthy();
  expect(within(plan).getByText('逃跑续搜 · 会执行')).toBeTruthy();
  const stop = screen.getAllByRole('button', { name: '停止' }).find(button => !button.disabled);
  expect(stop).toBeTruthy();
});

test('starter automation is explained where it is enabled and makes incompatible features inert', async () => {
  fixture();
  renderStatic();
  const start = await screen.findByRole('region', { name: '起点与测种' }, { timeout: 5000 });
  const toggle = within(start).getByRole('checkbox', { name: '御三家全自动' });
  expect(within(start).getByText(/过场、同步、逃跑续搜不适用/)).toBeTruthy();
  fireEvent.click(toggle);
  const escape = screen.getByRole('region', { name: '逃跑续搜' });
  expect(within(escape).getByText('御三家全自动不适用')).toBeTruthy();
  expect(within(escape).getByRole('switch', { name: '启用逃跑续搜' }).disabled).toBe(true);
  expect(within(screen.getByRole('region', { name: '自动反查' })).getByText('内置反查 · 会执行')).toBeTruthy();
  expect(screen.queryByLabelText('撞帧脚本')).toBeNull();
});
