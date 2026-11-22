import type { Ref } from 'vue'
import type { ManualChoices, ManualPreferences, Snapshot } from '../api/types'
import { computed, onBeforeUnmount, ref, shallowRef, watch } from 'vue'
import { api, RequestError } from '../api'

export const defaultChoices = (): ManualChoices => ({ groupId: '', clientKeyId: '', model: '', concurrency: 1 })

export function useManualChoices(snapshot: Ref<Snapshot>) {
  const choices = shallowRef(defaultChoices())
  const ready = ref(false)
  const saving = ref(false)
  const saveError = ref('')
  const models = ref<string[]>([])
  const modelsLoading = ref(false)
  const modelError = ref('')
  let version: number | null = null
  let pending = false
  let stopped = false
  let conflicted = false
  let modelEpoch = 0
  let defaultForSelectedKey = ''

  function restore(state: ManualPreferences) {
    if (saving.value || pending || (state.version ?? 0) < (version ?? 0))
      return
    if (conflicted && state.version === version)
      return
    if (!ready.value || state.version !== version) {
      defaultForSelectedKey = ''
      version = state.version
      choices.value = state.choices
      ready.value = true
      conflicted = false
      saveError.value = ''
    }
  }

  async function persist() {
    if (saving.value || !ready.value)
      return
    saving.value = true
    saveError.value = ''
    try {
      while (pending) {
        if (stopped)
          break
        pending = false
        const result = await api.savePreferences(choices.value, version)
        version = result.version
      }
    }
    catch (e) {
      if (e instanceof RequestError && (e.status === 409 || e.status === 400)) {
        pending = false
        conflicted = e.status === 409
        ready.value = false
        defaultForSelectedKey = ''
        saveError.value = '选择已变更或不可用，请刷新后重新选择'
      }
      else {
        pending = true
        saveError.value = '手动选择尚未保存，请重试'
      }
    }
    finally { saving.value = false }
  }

  function change(patch: Partial<ManualChoices>) {
    if (!ready.value)
      return
    choices.value = { ...choices.value, ...patch }
    pending = true
    void persist()
  }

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

  return { group, key, model, concurrency, models, modelsLoading, groupMissing, keyMissing, modelMissing, modelError, saveError, ready, saving, persist, restore, loadModels }
}
