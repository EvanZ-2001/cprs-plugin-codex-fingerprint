import type { Ref } from 'vue'
import type { ManualChoices, ManualEffort, ManualPreferences, ReasoningEffort, Snapshot } from '../api/types'
import { computed, onBeforeUnmount, ref, shallowRef, watch } from 'vue'
import { api, RequestError } from '../api'

export const defaultChoices = (): ManualChoices => ({ groupId: '', clientKeyId: '', model: '', concurrency: 1 })

function useSavedChoice<T>(initial: T, save: (value: T, version: number | null) => Promise<{ version: number | null }>) {
  const value = shallowRef<T>(initial)
  const ready = ref(false)
  const saving = ref(false)
  const saveError = ref('')
  let version: number | null = null
  let conflicted = false
  let pending = false
  let stopped = false

  function restore(next: T, nextVersion: number | null) {
    if (saving.value || pending || (nextVersion ?? 0) < (version ?? 0))
      return false
    if (conflicted && nextVersion === version)
      return false
    if (!ready.value || nextVersion !== version) {
      conflicted = false
      version = nextVersion
      value.value = next
      ready.value = true
      saveError.value = ''
      return true
    }
    return false
  }

  async function persist() {
    if (saving.value || !ready.value || !pending)
      return
    saving.value = true
    saveError.value = ''
    try {
      while (pending) {
        if (stopped)
          break
        pending = false
        const result = await save(value.value, version)
        version = result.version
      }
    }
    catch (e) {
      if (e instanceof RequestError && (e.status === 409 || e.status === 400)) {
        pending = false
        conflicted = e.status === 409
        ready.value = false
        saveError.value = '选择已变更或不可用，请刷新后重新选择'
      }
      else {
        pending = true
        saveError.value = '手动选择尚未保存，请重试'
      }
    }
    finally { saving.value = false }
  }

  function change(next: T) {
    if (!ready.value)
      return
    value.value = next
    pending = true
    void persist()
  }
  onBeforeUnmount(() => {
    stopped = true
  })
  return { value, ready, saving, saveError, persist, restore, change }
}

export function useManualChoices(snapshot: Ref<Snapshot>) {
  const base = useSavedChoice(defaultChoices(), api.savePreferences)
  const effort = useSavedChoice<ReasoningEffort | null>(null, api.saveEffort)
  const choices = base.value
  const models = ref<string[]>([])
  const modelsLoading = ref(false)
  const modelError = ref('')
  let stopped = false
  let modelEpoch = 0
  let defaultForSelectedKey = ''

  function restore(state: ManualPreferences, strength: ManualEffort) {
    if (base.restore(state.choices, state.version))
      defaultForSelectedKey = ''
    effort.restore(strength.choice.reasoningEffort, strength.version)
  }
  const change = (patch: Partial<ManualChoices>) => base.change({ ...choices.value, ...patch })
  const reasoningEffort = computed({ get: () => effort.value.value, set: effort.change })
  const ready = computed(() => base.ready.value && effort.ready.value)
  const saving = computed(() => base.saving.value || effort.saving.value)
  const saveError = computed(() => base.saveError.value || effort.saveError.value)
  const persist = () => Promise.all([base.persist(), effort.persist()])

  const groupMissing = computed(() => !!choices.value.groupId && !snapshot.value.groups.some(g => g.id === choices.value.groupId))
  const keyMissing = computed(() => !!choices.value.clientKeyId && !snapshot.value.keys.some(k => k.enabled && k.id === choices.value.clientKeyId))
  const group = computed({
    get: () => groupMissing.value ? undefined : choices.value.groupId,
    set: (id: string | undefined) => {
      if (id !== undefined)
        change({ groupId: id })
    },
  })
  const key = computed({
    get: () => keyMissing.value ? '' : choices.value.clientKeyId,
    set: (id: string) => {
      if (id !== choices.value.clientKeyId) {
        defaultForSelectedKey = id
        change({ clientKeyId: id, model: '' })
      }
    },
  })
  const concurrency = computed({
    get: () => choices.value.concurrency,
    set: (value: number) => change({ concurrency: value }),
  })
  const defaultModel = () => models.value.includes('gpt-6.1-sol') ? 'gpt-6.1-sol' : models.value[0] || ''
  const model = computed({
    get: () => choices.value.model ? (models.value.includes(choices.value.model) ? choices.value.model : '') : defaultModel(),
    set: (value: string) => {
      if (models.value.includes(value))
        change({ model: value })
    },
  })
  const modelMissing = computed(() => !!key.value && !!choices.value.model && !modelsLoading.value && !modelError.value && !model.value)

  async function loadModels() {
    const epoch = ++modelEpoch
    const id = key.value
    models.value = []
    modelError.value = ''
    modelsLoading.value = !!id
    if (!id)
      return
    try {
      const result = await api.models(id)
      if (stopped || epoch !== modelEpoch)
        return
      models.value = result.models
      if (id === defaultForSelectedKey && !choices.value.model && defaultModel()) {
        defaultForSelectedKey = ''
        change({ model: defaultModel() })
      }
    }
    catch {
      if (!stopped && epoch === modelEpoch)
        modelError.value = '模型目录读取失败，请重试'
    }
    finally {
      if (epoch === modelEpoch)
        modelsLoading.value = false
    }
  }
  watch(key, loadModels, { flush: 'sync' })
  onBeforeUnmount(() => {
    stopped = true
    modelEpoch++
  })

  return { group, key, model, reasoningEffort, concurrency, models, modelsLoading, groupMissing, keyMissing, modelMissing, modelError, saveError, ready, saving, persist, restore, loadModels }
}
