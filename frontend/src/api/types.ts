export type ReasoningEffort = 'low' | 'medium' | 'high' | 'xhigh' | 'max'
export interface Candidate { model: string, display_name: string, family_name: string, probability: number | null, score: number }
export interface Attribution { decision: string, prediction: string, prediction_name: string, probability: number | null, family_prediction_name: string, used_outputs: number, results: Candidate[] }
export interface Usage { input_tokens: number | null, output_tokens: number | null, reasoning_tokens: number | null }
export interface Sample { prompt: string, instructions: string, text: string, expected_count: number, parsed_numbers: number, accepted: boolean, attempts: number, error: string | null }
export type Verdict = 'consistent' | 'degraded' | 'routed' | 'gray' | 'mismatch' | 'queued' | 'running' | 'cancelled' | 'failed' | 'interrupted' | 'inconclusive' | 'skipped'
export type GrayReason = 'below_threshold' | 'not_model'
export interface Assessment { verdict: Verdict, reason?: GrayReason, model?: string }
export interface Record { verdict: Verdict, rule_version?: number, assessment?: Assessment, reasoning_effort?: ReasoningEffort, reference_covered?: boolean, inspection?: { plan_id: string, round_id: string, group_ids: string[] }, id: string, time: string, model: string, status: string, error: string | null, concurrency: number, duration_ms: number, detector_revision: string, attribution: Attribution | null, usage: Usage, samples: Sample[] }
export interface Account { id: string, name: string, email: string | null, enabled: boolean, groupIds: string[], records: Record[], running: { model: string, done: number, total: number, status: string, cancelling: boolean } | null }
export interface ManualChoices { groupId: string, clientKeyId: string, model: string, concurrency: number }
export interface ManualPreferences { choices: ManualChoices, version: number | null }
export interface ManualEffort { choice: { reasoningEffort: ReasoningEffort | null }, version: number | null }
export interface Snapshot { manualReasoningEffort: ManualEffort, manualPreferences: ManualPreferences, accounts: Account[], keys: { id: string, name: string, enabled: boolean }[], groups: { id: string, name: string, enabled: boolean }[], storageError: string | null, detectorRevision: string, aliases: { [key: string]: string } }
export interface Host { version: number, theme: 'light' | 'dark', request: (input: { method: string, path: string, contentType?: string, body?: string }) => Promise<{ status: number, contentType: string, body: ArrayBuffer }> }
declare global { interface Window { codexProxyPlugin?: Host } }

export interface InspectionPlan {
  id: string
  name: string
  clientKeyId: string
  model: string
  reasoningEffort?: ReasoningEffort
  intervalHours: number
  concurrency: number
  notify: boolean
  enabled: boolean
  nextAt: number
  pausedReason: string | null
  activeRound: string | null
  rounds: string[]
  outcomes: { [key: string]: string }
}
export interface InspectionEntry { reason?: GrayReason, identifiedModel?: string, usedOutputs?: number, accountId: string, name: string, recordId: string, status: string, prediction: string | null, probability: number | null, error: string | null, recovered: boolean, recoveredFrom?: 'degraded' }
export interface InspectionRound {
  ruleVersion?: number
  canRetry: boolean
  referenceCovered?: boolean
  id: string
  planId: string
  planName: string
  model: string
  reasoningEffort?: ReasoningEffort
  trigger: string
  startedAt: number
  finishedAt: number | null
  status: string
  groupIds: string[]
  entries: InspectionEntry[]
  error: string | null
  notification: { status: string, attempts: number, next_at: number, error: string | null }
}
export interface InspectionSnapshot {
  keyScopes: { [key: string]: { groupIds: string[], error: string | null } }
  plans: InspectionPlan[]
  rounds: InspectionRound[]
  version: number | null
  telegram: { enabled: boolean, configured: boolean, proxyMode: string, error: string | null }
}
export interface PlanForm { id: string | null, name: string, clientKeyId: string, model: string, reasoningEffort: ReasoningEffort | null, intervalHours: number, concurrency: number, notify: boolean }
