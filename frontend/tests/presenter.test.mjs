import assert from 'node:assert/strict'
import { entryDescription, probabilityPercent, recentResults, recordDescription } from '../src/presenter.ts'

const grayRecords = ['below_threshold', 'not_model'].map(reason => ({
  verdict: 'gray',
  rule_version: 1,
  assessment: { verdict: 'gray', reason },
}))

// 路由和两种灰测均计为通过，混合历史按各条记录的原规则计数。
{
  const records = [
    { verdict: 'consistent', rule_version: 1 },
    ...grayRecords,
    { verdict: 'degraded', rule_version: 1 },
    { verdict: 'routed', rule_version: 1 },
    { verdict: 'inconclusive', rule_version: 1 },
    { verdict: 'consistent' },
    { verdict: 'mismatch' },
    { verdict: 'inconclusive', attribution: { decision: 'not_model' } },
  ]
  const history = recentResults(records)
  assert.equal(history.passed, 5)
  assert.equal(history.evaluated, 7)
  assert.equal(history.rate, '71.4%')
  assert.match(history.cells.at(-1).title, /旧规则/)
  assert.match(history.cells[1].title, /灰测新模型.*不符合参考库中已有模型/)
  assert.match(history.cells[2].title, /灰测新模型.*不像语言模型回答/)
  assert.equal(recentResults(grayRecords).rate, '100.0%')
  assert.equal(recentResults([{ verdict: 'failed' }, { verdict: 'cancelled' }]).rate, '—')
  const routedRecords = Array.from({ length: 20 }, () => ({ verdict: 'routed' }))
  const window = recentResults([{ verdict: 'degraded' }, ...routedRecords])
  assert.equal(window.passed, 20)
  assert.equal(window.evaluated, 20)
  assert.equal(window.rate, '100.0%')
}

// 阈值附近如实显示，详情与巡检显示相同的序列判断和有效份数。
{
  assert.equal(probabilityPercent(0.84999), '84.999%')
  assert.equal(probabilityPercent(0.85), '85.0%')
  assert.equal(probabilityPercent(0.85001), '85.001%')
  assert.equal(probabilityPercent(0.85 - Number.EPSILON), '<85%')
  const detail = recordDescription({
    ...grayRecords[1],
    attribution: { decision: 'not_model', used_outputs: 1, probability: null },
  })
  assert.equal(detail, '不像语言模型回答 · 有效回答 1/3')
  assert.equal(entryDescription({ status: 'gray', reason: 'not_model', usedOutputs: 1 }), detail)
  assert.equal(entryDescription({ status: 'routed', prediction: 'gpt-6.2-sol', probability: 0.9 }), '路由到 gpt-6.2-sol · 90.0%')
}
