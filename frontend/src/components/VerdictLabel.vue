<script setup lang="ts">
import { verdictLabel } from '../presenter'

defineProps<{ verdict: string, legacy?: boolean }>()
</script>

<template>
  <span class="verdict-label" :data-verdict="verdict">{{ verdictLabel(verdict) }}<span v-if="legacy" class="ml-1 text-z-xs font-normal text-z-text-secondary">（旧规则）</span></span>
</template>
