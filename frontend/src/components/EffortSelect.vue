<script setup lang="ts">
import type { ReasoningEffort } from '../api/types'
import { ZSelect } from '@codex-proxy/ui'
import { computed } from 'vue'
import { effortOptions } from '../presenter'

const model = defineModel<ReasoningEffort | null>({ required: true })
const selected = computed({
  get: () => model.value ?? '',
  set: (value: ReasoningEffort | '') => { model.value = value || null },
})
</script>

<template>
  <ZSelect v-model="selected" :options="effortOptions" />
</template>
