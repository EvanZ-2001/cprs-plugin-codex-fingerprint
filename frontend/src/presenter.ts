import type { ReasoningEffort, Record, SnapshotRecord } from './api/types'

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

export function outcome(record: Record | undefined, aliases: { [key: string]: string }) {
  if (!record)
    return { label: '等待检测', detail: '尚无检测记录', tone: 'neutral' }
  const uncovered = record.reference_covered === false
  const explain = (detail: string) => [detail, uncovered && '参考库未覆盖'].filter(Boolean).join(' · ')
  const states: { [key: string]: string } = { queued: '等待执行', running: '检测中', failed: '检测失败', cancelled: '已停止', skipped: '已跳过' }
  if (states[record.status])
    return { label: states[record.status], detail: explain(record.error || ''), tone: record.status === 'failed' ? 'error' : 'neutral' }
  const a = record.attribution
  if (!a)
    return { label: '无有效结果', detail: explain(record.error || ''), tone: 'neutral' }
  if (a.decision === 'not_model')
    return { label: '不像语言模型回答', detail: explain('数字变化方式异常，未生成排名'), tone: 'warning' }
  if (uncovered) {
    const probability = a.probability == null ? '部分结果' : `库内概率 ${percent(a.probability)}`
    return { label: '参考库未覆盖', detail: `请求 ${record.model} · 最接近候选 ${a.prediction_name} · ${probability}`, tone: 'warning' }
  }
  const normalize = (name: string) => {
    const id = name.trim().toLowerCase().split('/').at(-1) || ''
    return aliases[id] || id
  }
  const same = normalize(record.model) === normalize(a.prediction)
  return { label: a.prediction_name, detail: `${same ? '与测试模型一致' : '与测试模型不一致'}${record.status === 'partial' ? ' · 部分结果' : ''}`, tone: same ? 'success' : 'warning' }
}

export function timestamp(s: string) {
  const date = new Date(s)
  return Number.isFinite(date.getTime()) ? date.toLocaleString('zh-CN', { hour12: false }) : '时间未知'
}

const verdictLabels = {
  consistent: '符合预期',
  mismatch: '不符合预期',
  queued: '等待执行',
  running: '正在检测',
  cancelled: '已停止',
  failed: '检测失败',
  interrupted: '检测中断',
  inconclusive: '无法判定',
}

export function recentResults(records: SnapshotRecord[]) {
  const cells = records.slice(-20).map((record) => {
    const time = timestamp(record.time)
    const label = [time, record.inspection ? '巡检' : '手动', record.model, verdictLabels[record.verdict]]
    if (record.reference_covered === false)
      label.push('参考库未覆盖')
    return { id: record.id, verdict: record.verdict, title: label.join(' · '), time }
  })
  const passed = cells.filter(c => c.verdict === 'consistent').length
  const evaluated = passed + cells.filter(c => c.verdict === 'mismatch').length
  return { cells, padding: 20 - cells.length, passed, evaluated, rate: percent(evaluated ? passed / evaluated : null), latest: cells.at(-1)?.time ?? '尚无检测' }
}

export const tokens = (n: number | null) => n == null ? '未知' : n.toLocaleString('zh-CN')
