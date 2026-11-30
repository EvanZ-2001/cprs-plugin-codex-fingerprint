import type { Record, Snapshot } from '../api/types'
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { api } from '../api'
import { defaultChoices, useManualChoices } from './useManualChoices'

export function useFingerprint() {
  const snapshot = ref<Snapshot>({ manualReasoningEffort: { choice: { reasoningEffort: null }, version: null }, manualPreferences: { choices: defaultChoices(), version: null }, accounts: [], keys: [], groups: [], storageError: null, detectorRevision: '', aliases: {} })
  const loading = ref(true)
  const error = ref('')
  const notice = ref('')
  const busy = ref(false)
  const manual = useManualChoices(snapshot)
  const { group, key, model, reasoningEffort, concurrency } = manual
  const selected = ref<string[]>([])
  const expanded = ref<string[]>([])
  const detail = ref<Record | null>(null)
  const detailOpen = ref(false)
  const confirmClear = ref(false)
  const clearIds = ref<string[]>([])
  const visible = computed(() => snapshot.value.accounts.filter(a => group.value === '' || (group.value !== undefined && a.groupIds.includes(group.value))))
  const available = computed(() => visible.value.filter(a => a.enabled && !a.running))
  const targets = computed(() => available.value.filter(a => !selected.value.length || selected.value.includes(a.id)))
  const running = computed(() => visible.value.filter(a => a.running))
  let stopped = false
  let timer: ReturnType<typeof setTimeout> | undefined
  let refreshing = false

  async function refresh() {
    if (refreshing || stopped)
      return
    refreshing = true
    try {
      const next = await api.snapshot()
      if (!stopped) {
        snapshot.value = next
        manual.restore(next.manualPreferences, next.manualReasoningEffort)
        error.value = ''
      }
    }
    catch (e) {
      if (!stopped)
        error.value = e instanceof Error ? e.message : '读取检测记录失败'
    }
    finally {
      loading.value = false
      refreshing = false
    }
  }
  async function poll() {
    await refresh()
    if (!stopped)
      timer = setTimeout(poll, snapshot.value.accounts.some(a => a.running) ? 1500 : 8000)
  }
  watch(group, () => {
    selected.value = []
  })
  async function action(task: () => Promise<string>) {
    busy.value = true
    error.value = ''
    notice.value = ''
    try {
      notice.value = await task()
      await refresh()
    }
    catch (e) { error.value = e instanceof Error ? e.message : '操作未完成' }
    finally { busy.value = false }
  }
  const run = (ids = targets.value.map(a => a.id)) => action(async () => {
    if (!manual.ready.value || group.value === undefined || !key.value || !model.value)
      throw new Error('请确认分组、执行 Key 和请求模型')
    const result = await api.run({ accountIds: ids, groupId: group.value || null, clientKeyId: key.value, model: model.value, reasoningEffort: reasoningEffort.value, concurrency: concurrency.value })
    return `已提交 ${result.started} 个账号${result.busy ? `，${result.busy} 个正在检测` : ''}`
  })
  const cancel = (ids = running.value.map(a => a.id)) => action(async () => `已请求停止 ${(await api.cancel(ids)).cancelled} 个账号`)
  function askClear(all: boolean) {
    clearIds.value = (all ? snapshot.value.accounts : visible.value).map(a => a.id)
    confirmClear.value = true
  }
  const clear = () => action(async () => {
    const result = await api.clear(clearIds.value)
    confirmClear.value = false
    return `已清空 ${result.cleared} 个账号的记录`
  })
  const showDetail = (account: string, id: string) => action(async () => {
    detail.value = await api.record(account, id)
    detailOpen.value = true
    return ''
  })
  function select(id: string, value: boolean) {
    selected.value = value ? [...new Set([...selected.value, id])] : selected.value.filter(x => x !== id)
  }
  function expand(id: string) {
    expanded.value = expanded.value.includes(id) ? expanded.value.filter(x => x !== id) : [...expanded.value, id]
  }
  function selectAll(value: boolean) {
    selected.value = value ? available.value.map(a => a.id) : []
  }
  onMounted(poll)
  onBeforeUnmount(() => {
    stopped = true
    clearTimeout(timer)
  })
  return { snapshot, loading, error, notice, busy, ...manual, selected, expanded, detail, detailOpen, confirmClear, clearIds, visible, available, targets, running, refresh, run, cancel, askClear, clear, showDetail, select, expand, selectAll }
}
