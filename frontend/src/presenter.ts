import type { InspectionEntry, ReasoningEffort, Record } from './api/types'

const efforts: { value: ReasoningEffort, label: string }[] = [
  { value: 'low', label: '低（low）' },
  { value: 'medium', label: '中（medium）' },
  { value: 'high', label: '高（high）' },
  { value: 'xhigh', label: '很高（xhigh）' },
  { value: 'max', label: '最高（max）' },
]
export const effortOptions = [{ value: '', label: '跟随模型默认' }, ...efforts]
export const effortLabel = (value?: ReasoningEffort | null) => efforts.find(option => option.value === value)?.label ?? '未指定'

export const percent = (n: number | null | undefined) => n == null ? '—' : `${(n * 100).toFixed(1)}%`

/** 门槛附近增加小数位，避免把门槛以下的结果显示为已达门槛。 */
export function probabilityPercent(value: number | null | undefined) {
  if (value == null || !Number.isFinite(value))
    return '—'
  const percentValue = value * 100
  const threshold = [80, 85, 95].find(n => value !== n / 100 && percentValue.toFixed(1) === n.toFixed(1))
  if (threshold !== undefined) {
    const precise = new Intl.NumberFormat('zh-CN', { maximumFractionDigits: 5 }).format(percentValue)
    return precise === String(threshold) ? `${value < threshold / 100 ? '<' : '>'}${threshold}%` : `${precise}%`
  }
  return percent(value)
}

export function timestamp(s: string) {
  const date = new Date(s)
  return Number.isFinite(date.getTime()) ? date.toLocaleString('zh-CN', { hour12: false }) : '时间未知'
}

const verdictLabels: { [key: string]: string } = {
  consistent: '指纹一致',
  degraded: '降智',
  routed: '路由',
  gray: '疑似灰测新模型',
  mismatch: '指纹不一致',
  queued: '等待执行',
  running: '正在检测',
  cancelled: '已停止',
  failed: '检测失败',
  interrupted: '检测中断',
  inconclusive: '无法判定',
  skipped: '已跳过',
  disabled: '账号停用',
  busy: '账号正在检测',
}

export const verdictLabel = (verdict: string) => verdictLabels[verdict] || verdict

function resultDescription(verdict: string, reason: string | undefined, model: string | null | undefined, probability: number | null | undefined, used: number | undefined) {
  const parts: string[] = []
  if (reason === 'not_model') {
    parts.push('不像语言模型回答')
  }
  else if (verdict === 'gray' || reason === 'below_threshold') {
    parts.push('不符合参考库中已有模型')
    if (model)
      parts.push(`最接近候选 ${model}`)
  }
  else if (['consistent', 'degraded', 'routed', 'mismatch'].includes(verdict) && model) {
    parts.push(verdict === 'routed' ? `路由到 ${model}` : model)
  }
  else if (verdict === 'inconclusive' && used === 3 && probability == null) {
    parts.push('缺少可用校准概率')
  }

  if (parts.length && probability != null && reason !== 'not_model')
    parts.push(probabilityPercent(probability))
  if (used != null && (verdict === 'inconclusive' || reason === 'not_model'))
    parts.push(`有效回答 ${used}/3`)
  return parts.join(' · ')
}

export function recordDescription(record: Record) {
  const a = record.attribution
  const reason = record.assessment?.reason ?? (a?.decision === 'not_model' && record.verdict === 'inconclusive' ? 'not_model' : undefined)
  const description = resultDescription(record.verdict, reason, a?.prediction_name || record.assessment?.model, a?.probability, a?.used_outputs)
  return [description, record.reference_covered === false && '参考库未收录请求模型'].filter(Boolean).join(' · ')
}

export function entryDescription(entry: InspectionEntry) {
  const description = resultDescription(entry.status, entry.reason, entry.prediction || entry.identifiedModel, entry.probability, entry.usedOutputs)
  return [description, entry.error].filter(Boolean).join(' · ')
}

export const historyLimit = 40

export function recentResults(records: Record[]) {
  const cells = records.slice(-historyLimit).map((record) => {
    const time = timestamp(record.time)
    const label = [time, record.inspection ? '巡检' : '手动', record.model, verdictLabel(record.verdict), !record.rule_version && '旧规则', recordDescription(record)]
    return { id: record.id, verdict: record.verdict, title: label.filter(Boolean).join(' · '), time }
  })
  const grayCount = cells.filter(c => c.verdict === 'routed' || c.verdict === 'gray').length
  const passed = grayCount + cells.filter(c => c.verdict === 'consistent').length
  const evaluated = passed + cells.filter(c => ['degraded', 'mismatch'].includes(c.verdict)).length
  return {
    cells,
    padding: historyLimit - cells.length,
    passed,
    grayCount,
    evaluated,
    rate: percent(evaluated ? passed / evaluated : null),
    grayRate: percent(evaluated ? grayCount / evaluated : null),
    latest: cells.at(-1)?.time ?? '尚无检测',
  }
}

export const tokens = (n: number | null) => n == null ? '未知' : n.toLocaleString('zh-CN')
