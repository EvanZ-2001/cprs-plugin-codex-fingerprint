import type { Assessment, InspectionSnapshot, Record, Snapshot } from '../api/types'
import { applyTheme, createTheme } from '@codex-proxy/ui/theme'

function example(id: string, assessment: Assessment, prediction: string, probability: number | null, used = 3): Record {
  return {
    id,
    time: '2026-12-08T05:00:00Z',
    model: 'gpt-5.6-luna',
    verdict: assessment.verdict,
    rule_version: 1,
    assessment,
    status: used === 3 ? 'completed' : 'partial',
    error: null,
    concurrency: 1,
    duration_ms: 18000,
    detector_revision: 'sha256:preview',
    usage: { input_tokens: 42000, output_tokens: 2400, reasoning_tokens: 0 },
    samples: [{ prompt: '请写出 300 个整数（模拟数据）', instructions: '', text: '287, 43, 196…（模拟数据）', expected_count: 300, parsed_numbers: 300, accepted: true, attempts: 1, error: null }],
    attribution: {
      decision: assessment.reason === 'not_model' ? 'not_model' : '',
      prediction,
      prediction_name: prediction,
      probability,
      family_prediction_name: prediction ? 'GPT' : '',
      used_outputs: used,
      results: prediction ? [{ model: prediction, display_name: prediction, family_name: 'GPT', probability, score: 2 }] : [],
    },
  }
}

export function installPreview() {
  const degraded = example('demo-degraded', { verdict: 'degraded', model: 'gpt-6-luna' }, 'gpt-6-luna', 0.982)
  const routed = example('demo-routed', { verdict: 'routed', model: 'gpt-6.2-sol' }, 'gpt-6.2-sol', 0.901)
  const below = example('demo-below', { verdict: 'gray', reason: 'below_threshold' }, 'gpt-5.6-luna', 0.84999)
  const notModel = example('demo-sequence', { verdict: 'gray', reason: 'not_model' }, '', null, 2)
  const consistent = example('demo-consistent', { verdict: 'consistent', model: 'gpt-5.6-luna' }, 'gpt-5.6-luna', 0.85)
  const records = [consistent, routed, below, notModel, degraded]
  const snapshot: Snapshot = { manualReasoningEffort: { choice: { reasoningEffort: null }, version: null }, manualPreferences: { version: null, choices: { groupId: '', clientKeyId: '', model: '', concurrency: 1 } }, groups: [{ id: 'demo-group', name: '示例订阅分组', enabled: true }], keys: [{ id: 'demo-key', name: '示例检测 Key', enabled: true }], accounts: [{ id: 'demo-1', name: '示例订阅账号 A', email: null, enabled: true, groupIds: ['demo-group'], records, running: null }, { id: 'demo-2', name: '示例订阅账号 B', email: null, enabled: true, groupIds: ['demo-group'], records: [], running: null }], aliases: { 'gpt-6.1-sol': 'gpt-6-astra' }, storageError: null, detectorRevision: 'preview' }
  const inspections: InspectionSnapshot = {
    version: 1,
    keyScopes: { 'demo-key': { groupIds: ['demo-group'], error: null } },
    plans: [{ id: 'demo-plan', name: '订阅账号巡检', clientKeyId: 'demo-key', model: 'gpt-5.6-luna', intervalHours: 6, concurrency: 1, notify: true, enabled: true, nextAt: 1793649600, pausedReason: null, activeRound: null, rounds: ['demo-round'], outcomes: {} }],
    rounds: [{
      id: 'demo-round',
      ruleVersion: 1,
      canRetry: false,
      planId: 'demo-plan',
      planName: '订阅账号巡检',
      model: 'gpt-5.6-luna',
      trigger: 'scheduled',
      startedAt: 1796706000,
      finishedAt: 1796706180,
      status: 'completed',
      groupIds: ['demo-group'],
      error: null,
      entries: [
        { accountId: 'demo-1', name: '示例订阅账号 A', recordId: degraded.id, status: degraded.verdict, identifiedModel: 'gpt-6-luna', prediction: 'gpt-6-luna', probability: 0.982, usedOutputs: 3, error: null, recovered: false },
        { accountId: 'demo-2', name: '示例订阅账号 B', recordId: '', status: 'gray', reason: 'not_model', usedOutputs: 2, prediction: null, probability: null, error: null, recovered: false },
      ],
      notification: { status: 'sent', attempts: 1, next_at: 0, error: null },
    }],
    telegram: { enabled: true, configured: true, proxyMode: 'proxy', error: null },
  }
  applyTheme(document.documentElement, createTheme({ scheme: new URLSearchParams(location.search).get('theme') === 'dark' ? 'dark' : 'light' }))
  window.codexProxyPlugin = { version: 2, theme: 'light', async request(input) {
    let value: unknown = {}
    if (input.path === 'api/inspection')
      value = inspections
    if (input.path === 'api/inspection/key')
      value = { groupIds: ['demo-group'] }
    if (input.path === 'api/telegram/test')
      value = { checked: true }
    if (input.path === 'api/inspection/save') {
      const body = JSON.parse(input.body || '{}')
      const plan = { ...body, id: body.id || `demo-${Date.now()}`, enabled: false, nextAt: 0, pausedReason: null, activeRound: null, rounds: [], outcomes: {} }
      inspections.plans = [...inspections.plans.filter(p => p.id !== plan.id), plan]
      inspections.version = (inspections.version || 0) + 1
      value = { id: plan.id }
    }
    if (input.path === 'api/inspection/action') {
      const body = JSON.parse(input.body || '{}')
      const plan = inspections.plans.find(p => p.id === body.id)
      if (plan && ['enable', 'pause'].includes(body.action)) {
        plan.enabled = body.action === 'enable'
        plan.nextAt = Date.now() / 1000 + plan.intervalHours * 3600
      }
      if (body.action === 'delete')
        inspections.plans = inspections.plans.filter(p => p.id !== body.id)
      inspections.version = (inspections.version || 0) + 1
      value = { ok: true }
    }
    if (input.path === 'api/manual-reasoning-effort') {
      const { choice } = JSON.parse(input.body || '{}')
      const version = (snapshot.manualReasoningEffort.version ?? 0) + 1
      snapshot.manualReasoningEffort = { choice, version }
      value = { version }
    }
    if (input.path === 'api/manual-preferences') {
      const { choices } = JSON.parse(input.body || '{}')
      const version = (snapshot.manualPreferences.version ?? 0) + 1
      snapshot.manualPreferences = { choices, version }
      value = { version }
    }
    if (input.path === 'api/snapshot')
      value = snapshot
    if (input.path === 'api/models')
      value = { models: ['gpt-6.1-sol', 'gpt-5.6-luna', 'gpt-6-luna', 'gpt-6.2-sol'] }
    if (input.path === 'api/record')
      value = records.find(r => r.id === JSON.parse(input.body || '{}').id)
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
