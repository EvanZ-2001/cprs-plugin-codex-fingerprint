import assert from 'node:assert/strict'
import { entryDescription, probabilityPercent, recentResults, recordDescription, verdictLabel } from '../src/presenter.ts'

const grayRecords = ['below_threshold', 'not_model'].map(reason => ({
  verdict: 'gray',
  rule_version: 1,
  assessment: { verdict: 'gray', reason },
}))

// 路由和两种疑似灰测均计为通过，混合历史按各条记录的原规则计数。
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
  assert.equal(verdictLabel('gray'), '疑似灰测新模型')
  assert.equal(history.passed, 5)
  assert.equal(history.evaluated, 7)
  assert.equal(history.rate, '71.4%')
  assert.equal(history.grayCount, 3)
  assert.equal(history.grayRate, '42.9%')
  assert.match(history.cells.at(-1).title, /旧规则/)
  assert.match(history.cells[1].title, /疑似灰测新模型.*不符合参考库中已有模型/)
  assert.match(history.cells[2].title, /疑似灰测新模型.*不像语言模型回答/)
  assert.equal(recentResults(grayRecords).rate, '100.0%')
  for (const neutral of [[], [{ verdict: 'failed' }, { verdict: 'cancelled' }]]) {
    const result = recentResults(neutral)
    assert.equal(result.rate, '—')
    assert.equal(result.grayRate, '—')
    assert.equal(result.padding, 40 - neutral.length)
  }
}

{
  const copies = (verdict, count) => Array.from({ length: count }, () => ({ verdict }))
  const consistent = recentResults(copies('consistent', 20))
  assert.equal(consistent.padding, 20)
  assert.equal(consistent.rate, '100.0%')
  assert.equal(consistent.grayRate, '0.0%')

  const mixed = recentResults([
    ...copies('consistent', 24),
    ...copies('degraded', 6),
    ...copies('routed', 4),
    ...copies('gray', 4),
    ...copies('inconclusive', 2),
  ])
  assert.equal(mixed.padding, 0)
  assert.equal(mixed.evaluated, 38)
  assert.equal(mixed.passed, 32)
  assert.equal(mixed.grayCount, 8)
  assert.equal(mixed.rate, '84.2%')
  assert.equal(mixed.grayRate, '21.1%')

  const window = recentResults([{ verdict: 'degraded' }, ...copies('routed', 40)])
  assert.equal(window.cells.length, 40)
  assert.equal(window.passed, 40)
  assert.equal(window.evaluated, 40)
  assert.equal(window.rate, '100.0%')
  assert.equal(window.grayRate, '100.0%')
}

// 阈值附近如实显示，详情与巡检显示相同的序列判断和有效份数。
{
  assert.equal(probabilityPercent(0.79999), '79.999%')
  assert.equal(probabilityPercent(0.8), '80.0%')
  assert.equal(probabilityPercent(0.80001), '80.001%')
  assert.equal(probabilityPercent(0.8 - Number.EPSILON), '<80%')
  assert.equal(probabilityPercent(0.8 + Number.EPSILON), '>80%')
  assert.equal(probabilityPercent(0.84999), '84.999%')
  assert.equal(probabilityPercent(0.85), '85.0%')
  assert.equal(probabilityPercent(0.85001), '85.001%')
  assert.equal(probabilityPercent(0.85 - Number.EPSILON), '<85%')
  assert.equal(probabilityPercent(0.94999), '94.999%')
  assert.equal(probabilityPercent(0.95), '95.0%')
  assert.equal(probabilityPercent(0.95001), '95.001%')
  assert.equal(probabilityPercent(0.95 - Number.EPSILON), '<95%')
  assert.equal(probabilityPercent(0.95 + Number.EPSILON), '>95%')
  const detail = recordDescription({
    ...grayRecords[1],
    attribution: { decision: 'not_model', used_outputs: 1, probability: null },
  })
  assert.equal(detail, '不像语言模型回答 · 有效回答 1/3')
  assert.equal(entryDescription({ status: 'gray', reason: 'not_model', usedOutputs: 1 }), detail)
  assert.equal(entryDescription({ status: 'routed', prediction: 'gpt-6.2-sol', probability: 0.9 }), '路由到 gpt-6.2-sol · 90.0%')
}
