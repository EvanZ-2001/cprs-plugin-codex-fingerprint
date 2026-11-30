<script setup lang="ts">
import type { Record } from '../api/types'
import { ZDialog } from '@codex-proxy/ui'
import { effortLabel, outcome, percent, timestamp, tokens } from '../presenter'

defineProps<{ record: Record | null, aliases: { [key: string]: string } }>()
const open = defineModel<boolean>({ default: false })
</script>

<template>
  <ZDialog v-model="open" title="检测详情" width="56rem">
    <div v-if="record" class="flex flex-col gap-5">
      <p class="text-z-sm text-z-text-secondary">
        {{ record.model }} · 请求思考强度 {{ effortLabel(record.reasoning_effort) }} · {{ timestamp(record.time) }} · {{ (record.duration_ms / 1000).toFixed(1) }} 秒 · 并发 {{ record.concurrency }}
      </p>
      <div class="rounded-z bg-z-fill-quaternary p-4">
        <p class="text-z-xl font-semibold">
          {{ outcome(record, aliases).label }} <span v-if="record.reference_covered !== false" class="ml-2 font-mono">{{ percent(record.attribution?.probability) }}</span>
        </p>
        <p class="mt-1 text-z-sm text-z-text-secondary">
          {{ outcome(record, aliases).detail }}
        </p>
        <p v-if="record.attribution" class="mt-2 text-z-sm">
          模型家族 {{ record.attribution.family_prediction_name || '—' }} · 有效回答 {{ record.attribution.used_outputs }} / 3
        </p>
      </div>
      <p v-if="record.error" class="text-z-error" role="alert">
        {{ record.error }}
      </p>
      <p class="text-z-sm text-z-text-secondary">
        输入 {{ tokens(record.usage.input_tokens) }} · 输出 {{ tokens(record.usage.output_tokens) }} · 推理 {{ tokens(record.usage.reasoning_tokens) }} Token（含重试）
      </p>
      <section v-if="record.attribution?.results.length">
        <h3 class="mb-3 font-semibold">
          候选模型排行
        </h3>
        <p v-if="record.attribution.probability == null" class="mb-3 text-z-sm text-z-text-secondary">
          有效回答不足三条，不计算归因概率
        </p>
        <ol class="max-h-72 overflow-y-auto space-y-2">
          <li v-for="(candidate, i) in record.attribution.results" :key="candidate.model" class="grid grid-cols-[1.5rem_minmax(0,1fr)_4rem] items-center gap-3 text-z-sm">
            <span class="text-z-text-tertiary">{{ i + 1 }}</span>
            <div class="min-w-0">
              <span class="break-all font-mono">{{ candidate.display_name }}</span><div class="mt-1 h-1 rounded-full bg-z-fill-quaternary">
                <div class="h-1 rounded-full bg-z-primary" :style="{ width: `${(candidate.probability || 0) * 100}%` }" />
              </div>
            </div>
            <span class="text-right font-mono">{{ percent(candidate.probability) }}</span>
          </li>
        </ol>
      </section>
      <section>
        <h3 class="mb-3 font-semibold">
          挑战记录
        </h3>
        <details v-for="(sample, i) in record.samples" :key="i" class="mb-2 rounded-z bg-z-fill-quaternary p-3">
          <summary class="cursor-pointer text-z-sm">
            挑战 {{ i + 1 }} · {{ sample.parsed_numbers }} / {{ sample.expected_count }} 个数字 · {{ sample.attempts }} 次请求 · {{ sample.accepted ? '有效' : '未计入' }}
          </summary>
          <div v-if="sample.instructions" class="mt-3">
            <p class="text-z-sm text-z-text-secondary">
              开发者指令
            </p><pre class="mt-1 max-h-40 overflow-y-auto whitespace-pre-wrap break-words text-z-xs">{{ sample.instructions }}</pre>
          </div>
          <p class="mt-3 text-z-sm text-z-text-secondary">
            提示词
          </p><pre class="mt-1 max-h-40 overflow-y-auto whitespace-pre-wrap break-words text-z-xs">{{ sample.prompt }}</pre>
          <p class="mt-3 text-z-sm text-z-text-secondary">
            回答
          </p><pre class="mt-1 max-h-52 overflow-y-auto whitespace-pre-wrap break-words text-z-xs">{{ sample.text || '没有回答' }}</pre>
          <p v-if="sample.error" class="mt-2 text-z-sm text-z-error">
            {{ sample.error }}
          </p>
        </details>
      </section>
      <p class="break-all font-mono text-z-xs text-z-text-tertiary">
        参考库 {{ record.detector_revision }}
      </p>
    </div>
  </ZDialog>
</template>
