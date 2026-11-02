import type { Record, Snapshot } from '../api/types'
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { api } from '../api'

export function useFingerprint() {
  const snapshot = ref<Snapshot>({ accounts: [], keys: [], groups: [], storageError: null, detectorRevision: '', aliases: {} })
  const loading = ref(true)
  const error = ref('')
  const notice = ref('')
  const busy = ref(false)
  const group = ref('')
  const key = ref('')
  const model = ref('')
  const concurrency = ref(1)
  const models = ref<string[]>([])
  const modelsLoading = ref(false)
  const selected = ref<string[]>([])
  const expanded = ref<string[]>([])
  const detail = ref<Record | null>(null)
  const detailOpen = ref(false)
  const confirmClear = ref(false)
  const clearIds = ref<string[]>([])
  const visible = computed(() => snapshot.value.accounts.filter(a => !group.value || a.groupIds.includes(group.value)))
  const available = computed(() => visible.value.filter(a => a.enabled && !a.running))
  const targets = computed(() => available.value.filter(a => !selected.value.length || selected.value.includes(a.id)))
  const running = computed(() => visible.value.filter(a => a.running))
  let stopped = false
  let timer: ReturnType<typeof setTimeout> | undefined
  let refreshing = false
  let modelEpoch = 0

  async function refresh() {
    if (refreshing || stopped)
      return
    refreshing = true
    try {
      const next = await api.snapshot()
      if (!stopped) {
        snapshot.value = next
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
  watch(key, async (id) => {
    const epoch = ++modelEpoch
    models.value = []
    model.value = ''
    if (!id)
      return
    modelsLoading.value = true
    try {
      const result = await api.models(id)
      if (epoch !== modelEpoch || stopped)
        return
      models.value = result.models
      model.value = result.models.includes('gpt-6.1-sol') ? 'gpt-6.1-sol' : result.models[0] || ''
    }
    catch (e) {
      if (epoch === modelEpoch)
        error.value = e instanceof Error ? e.message : '模型目录读取失败'
    }
    finally {
      if (epoch === modelEpoch)
        modelsLoading.value = false
    }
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
    const result = await api.run({ accountIds: ids, groupId: group.value || null, clientKeyId: key.value, model: model.value, concurrency: concurrency.value })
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
    modelEpoch++
  })
  return { snapshot, loading, error, notice, busy, group, key, model, concurrency, models, modelsLoading, selected, expanded, detail, detailOpen, confirmClear, clearIds, visible, available, targets, running, refresh, run, cancel, askClear, clear, showDetail, select, expand, selectAll }
}
