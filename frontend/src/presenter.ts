import type { Record } from './api/types'

export function outcome(record: Record | undefined, aliases: { [key: string]: string }) {
  if (!record)
    return { label: '等待检测', detail: '尚无检测记录', tone: 'neutral' }
  const states: { [key: string]: string } = { queued: '等待执行', running: '检测中', failed: '检测失败', cancelled: '已停止', skipped: '已跳过' }
  if (states[record.status])
    return { label: states[record.status], detail: record.error || '', tone: record.status === 'failed' ? 'error' : 'neutral' }
  const a = record.attribution
  if (!a)
    return { label: '无有效结果', detail: record.error || '', tone: 'neutral' }
  if (a.decision === 'not_model')
    return { label: '不像语言模型回答', detail: '数字变化方式异常，未生成排名', tone: 'warning' }
  const normalize = (name: string) => {
    const id = name.trim().toLowerCase().split('/').at(-1) || ''
    return aliases[id] || id
  }
  const same = normalize(record.model) === normalize(a.prediction)
  return { label: a.prediction_name, detail: `${same ? '与测试模型一致' : '与测试模型不一致'}${record.status === 'partial' ? ' · 部分结果' : ''}`, tone: same ? 'success' : 'warning' }
}

export const percent = (n: number | null | undefined) => n == null ? '—' : `${(n * 100).toFixed(1)}%`
export const timestamp = (s: string) => new Date(s).toLocaleString('zh-CN', { hour12: false })
export const tokens = (n: number | null) => n == null ? '未知' : n.toLocaleString('zh-CN')
