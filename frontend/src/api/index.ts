import type { InspectionSnapshot, ManualChoices, PlanForm, ReasoningEffort, Record, Snapshot } from './types'

export class RequestError extends Error {
  constructor(message: string, readonly status: number) { super(message) }
}

async function request<T>(path: string, body?: unknown): Promise<T> {
  const host = window.codexProxyPlugin
  if (!host)
    throw new Error('请从 codex-proxy-rs 插件页面打开')
  const response = await host.request({ method: body === undefined ? 'GET' : 'POST', path, ...(body === undefined ? {} : { contentType: 'application/json', body: JSON.stringify(body) }) })
  const value = JSON.parse(new TextDecoder().decode(response.body))
  if (response.status < 200 || response.status >= 300)
    throw new RequestError(value.error?.message || `请求失败（HTTP ${response.status}）`, response.status)
  return value as T
}

export const api = {
  inspection: () => request<InspectionSnapshot>('api/inspection'),
  savePlan: (body: PlanForm & { expectedVersion: number | null }) => request<{ id: string }>('api/inspection/save', body),
  planAction: (id: string, action: string, expectedVersion: number | null, roundId?: string) => request('api/inspection/action', { id, action, expectedVersion, roundId }),
  keyScope: (clientKeyId: string) => request<{ groupIds: string[] }>('api/inspection/key', { clientKeyId }),
  checkTelegram: () => request<{ checked: boolean }>('api/telegram/test', {}),
  savePreferences: (choices: ManualChoices, expectedVersion: number | null) => request<{ version: number | null }>('api/manual-preferences', { choices, expectedVersion }),
  saveEffort: (reasoningEffort: ReasoningEffort | null, expectedVersion: number | null) => request<{ version: number | null }>('api/manual-reasoning-effort', { choice: { reasoningEffort }, expectedVersion }),
  snapshot: () => request<Snapshot>('api/snapshot'),
  models: (clientKeyId: string) => request<{ models: string[] }>('api/models', { clientKeyId }),
  run: (body: { accountIds: string[], groupId: string | null, clientKeyId: string, model: string, reasoningEffort: ReasoningEffort | null, concurrency: number }) => request<{ started: number, busy: number }>('api/run', body),
  cancel: (accountIds: string[]) => request<{ cancelled: number }>('api/cancel', { accountIds }),
  clear: (accountIds: string[]) => request<{ cleared: number }>('api/clear', { accountIds }),
  record: (accountId: string, id: string) => request<Record>('api/record', { accountId, id }),
}
