<script setup lang="ts">
import type { SnapshotRecord } from '../api/types'
import { computed } from 'vue'
import { recentResults } from '../presenter'

const props = defineProps<{ records: SnapshotRecord[] }>()
const history = computed(() => recentResults(props.records))
</script>

<template>
  <div class="flex flex-wrap items-start gap-x-5 gap-y-2">
    <div class="min-w-0">
      <span class="text-z-xs text-z-text-secondary">近 20 次</span>
      <div class="history-strip mt-1" role="group" aria-label="最近 20 次检测，从旧到新">
        <span v-for="n in history.padding" :key="n" class="history-cell bg-z-fill-tertiary" aria-hidden="true" />
        <span
          v-for="cell in history.cells" :key="cell.id" class="history-cell"
          :class="{ 'bg-z-success': cell.verdict === 'consistent', 'bg-z-error': cell.verdict === 'mismatch', 'history-pending': cell.verdict !== 'consistent' && cell.verdict !== 'mismatch' }"
          role="img" :aria-label="cell.title" :title="cell.title"
        />
      </div>
    </div>
    <div class="text-z-xs">
      <span class="text-z-text-secondary">通过率</span>
      <p class="mt-1 font-semibold tabular-nums">
        {{ history.rate }}<span v-if="history.evaluated" class="ml-1 font-normal text-z-text-secondary">（{{ history.passed }}/{{ history.evaluated }}）</span>
      </p>
    </div>
    <div class="text-z-xs">
      <span class="text-z-text-secondary">最近检测时间</span>
      <p class="mt-1 tabular-nums">
        {{ history.latest }}
      </p>
    </div>
  </div>
</template>

<style scoped>
.history-strip {
  display: grid;
  grid-template-columns: repeat(20, minmax(0, 1fr));
  gap: 2px;
  width: 13.5rem;
  max-width: 100%;
}

.history-cell {
  aspect-ratio: 1;
  border-radius: 2px;
}

.history-pending {
  background: repeating-linear-gradient(
    135deg,
    var(--z-color-text-tertiary) 0 1px,
    var(--z-color-fill-tertiary) 1px 4px
  );
}
</style>
