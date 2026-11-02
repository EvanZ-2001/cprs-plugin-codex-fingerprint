import type { Record, Snapshot } from '../api/types'
import { applyTheme, createTheme } from '@codex-proxy/ui/theme'

export function installPreview() {
  const record: Record = { id: 'demo-record', time: '2026-11-02T12:00:00Z', model: 'gpt-6.1-sol', status: 'completed', error: null, concurrency: 3, duration_ms: 18000, detector_revision: 'sha256:preview', usage: { input_tokens: 42000, output_tokens: 2400, reasoning_tokens: 0 }, samples: [{ prompt: '请凭第一反应写出 300 个整数（模拟数据）', instructions: '', text: '287, 43, 196, 8, 331, 154…（模拟数据）', expected_count: 300, parsed_numbers: 300, accepted: true, attempts: 1, error: null }], attribution: { decision: '', prediction: 'gpt-5.6-luna', prediction_name: 'gpt-5.6-luna', probability: 0.982, family_prediction_name: 'GPT', used_outputs: 3, results: [{ model: 'gpt-5.6-luna', display_name: 'gpt-5.6-luna', family_name: 'GPT', probability: 0.982, score: 2 }, { model: 'gpt-6-astra', display_name: 'gpt-6-astra/6.1-sol', family_name: 'GPT', probability: 0.018, score: 1 }] } }
  const snapshot: Snapshot = { groups: [{ id: 'demo-group', name: '示例订阅分组', enabled: true }], keys: [{ id: 'demo-key', name: '示例检测 Key', enabled: true }], accounts: [{ id: 'demo-1', name: '示例订阅账号 A', email: null, enabled: true, groupIds: ['demo-group'], records: [record], running: null }, { id: 'demo-2', name: '示例订阅账号 B', email: null, enabled: true, groupIds: ['demo-group'], records: [], running: null }], aliases: { 'gpt-6.1-sol': 'gpt-6-astra' }, storageError: null, detectorRevision: 'preview' }
  applyTheme(document.documentElement, createTheme({ scheme: new URLSearchParams(location.search).get('theme') === 'dark' ? 'dark' : 'light' }))
  window.codexProxyPlugin = { version: 2, theme: 'light', async request(input) {
    let value: unknown = {}
    if (input.path === 'api/snapshot')
      value = snapshot
    if (input.path === 'api/models')
      value = { models: ['gpt-6.1-sol', 'gpt-5.6-luna'] }
    if (input.path === 'api/record')
      value = record
    if (input.path === 'api/run')
      value = { started: JSON.parse(input.body || '{}').accountIds.length, busy: 0 }
    if (input.path === 'api/clear') {
      snapshot.accounts.forEach((a) => {
        a.records = []
      })
      value = { cleared: 2 }
    }
    return { status: 200, contentType: 'application/json', body: new TextEncoder().encode(JSON.stringify(value)).buffer }
  } }
}
