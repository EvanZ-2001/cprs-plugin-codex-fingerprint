export interface Candidate { model: string, display_name: string, family_name: string, probability: number | null, score: number }
export interface Attribution { decision: string, prediction: string, prediction_name: string, probability: number | null, family_prediction_name: string, used_outputs: number, results: Candidate[] }
export interface Usage { input_tokens: number | null, output_tokens: number | null, reasoning_tokens: number | null }
export interface Sample { prompt: string, instructions: string, text: string, expected_count: number, parsed_numbers: number, accepted: boolean, attempts: number, error: string | null }
export interface Record { id: string, time: string, model: string, status: string, error: string | null, concurrency: number, duration_ms: number, detector_revision: string, attribution: Attribution | null, usage: Usage, samples: Sample[] }
export interface Account { id: string, name: string, email: string | null, enabled: boolean, groupIds: string[], records: Record[], running: { model: string, done: number, total: number, status: string, cancelling: boolean } | null }
export interface Snapshot { accounts: Account[], keys: { id: string, name: string, enabled: boolean }[], groups: { id: string, name: string, enabled: boolean }[], storageError: string | null, detectorRevision: string, aliases: { [key: string]: string } }
export interface Host { version: number, theme: 'light' | 'dark', request: (input: { method: string, path: string, contentType?: string, body?: string }) => Promise<{ status: number, contentType: string, body: ArrayBuffer }> }
declare global { interface Window { codexProxyPlugin?: Host } }
