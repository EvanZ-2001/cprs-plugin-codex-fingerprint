<script setup lang="ts">
import { ZButton, ZCard, ZCheckbox, ZConfigProvider, ZDialog, ZSelect } from '@codex-proxy/ui'
import { zhHans } from '@codex-proxy/ui/locale'
import { ChevronDown, Fingerprint, RefreshCw, Square, Trash2 } from '@lucide/vue'
import { ref } from 'vue'
import InspectionPanel from './components/InspectionPanel.vue'
import RecordDetail from './components/RecordDetail.vue'
import { useFingerprint } from './composables/useFingerprint'
import { outcome, percent, timestamp } from './presenter'

defineProps<{ preview: boolean }>()
const { snapshot, loading, error, notice, busy, group, key, model, concurrency, models, modelsLoading, groupMissing, keyMissing, modelMissing, modelError, saveError, saving, ready, persist, loadModels, selected, expanded, detail, detailOpen, confirmClear, clearIds, visible, available, targets, running, refresh, run, cancel, askClear, clear, showDetail, select, expand, selectAll } = useFingerprint()
const tab = ref('manual')
const tones: { [key: string]: string } = { neutral: 'text-z-text-secondary', warning: 'text-z-warning', success: 'text-z-success', error: 'text-z-error' }
</script>

<template>
  <ZConfigProvider :locale="zhHans">
    <main class="flex min-w-0 flex-col gap-4 font-sans text-z-text" style="min-height: inherit">
      <p v-if="preview" class="rounded-z bg-z-warning-container p-3 text-z-sm text-z-warning-on-container">
        独立模拟预览 · 不调用真实账号或模型
      </p>
      <nav class="flex gap-2" aria-label="检测方式">
        <ZButton :type="tab === 'manual' ? 'primary' : 'default'" @click="tab = 'manual'">
          手动检测
        </ZButton>
        <ZButton :type="tab === 'inspection' ? 'primary' : 'default'" @click="tab = 'inspection'">
          定时巡检
        </ZButton>
      </nav>
      <InspectionPanel v-if="tab === 'inspection'" :snapshot="snapshot" @detail="showDetail" />
      <div v-show="tab === 'manual'" class="flex flex-col gap-4">
        <ZCard>
          <div class="grid grid-cols-1 gap-4 sm:grid-cols-2 xl:grid-cols-[1.3fr_1fr_1fr_8rem]">
            <div>
              <p class="mb-2 text-z-sm text-z-text-secondary">
                账号分组
              </p><ZSelect v-model="group" :disabled="!ready" :placeholder="groupMissing ? '原分组已不可用，请重新选择' : '选择分组'" :options="[{ value: '', label: '全部分组' }, ...snapshot.groups.map(g => ({ value: g.id, label: g.name }))]" aria-label="账号分组" />
            </div>
            <div>
              <p class="mb-2 text-z-sm text-z-text-secondary">
                执行 Key
              </p><ZSelect v-model="key" :disabled="!ready" :options="snapshot.keys.filter(k => k.enabled).map(k => ({ value: k.id, label: k.name }))" :placeholder="keyMissing ? '原 Key 已不可用，请重新选择' : '选择可访问目标账号的 Key'" aria-label="执行 Key" />
            </div>
            <div>
              <p class="mb-2 text-z-sm text-z-text-secondary">
                请求模型
              </p><ZSelect v-model="model" :options="models.map(m => ({ value: m, label: m }))" :disabled="!ready || modelsLoading || !key" :placeholder="modelsLoading ? '读取模型中' : modelMissing ? '原模型已不可用，请重新选择' : key ? '选择模型' : '请先选择 Key'" aria-label="请求模型" />
            </div>
            <div>
              <p class="mb-2 text-z-sm text-z-text-secondary">
                每账号并发
              </p><ZSelect v-model="concurrency" :disabled="!ready" :options="[1, 2, 3].map(n => ({ value: n, label: `${n}` }))" aria-label="每账号并发" />
            </div>
          </div>
          <div v-if="saveError || modelError" class="mt-3 text-z-sm text-z-warning" role="alert">
            <p v-if="saveError">
              {{ saveError }} <ZButton size="small" @click="ready ? persist() : refresh()">
                重试保存或读取
              </ZButton>
            </p>
            <p v-if="modelError">
              {{ modelError }} <ZButton size="small" @click="loadModels()">
                重试模型目录
              </ZButton>
            </p>
          </div>
          <p v-if="saving" class="mt-2 text-z-xs text-z-text-secondary" role="status">
            正在保存手动选择…
          </p>
          <div class="mt-5 flex flex-wrap items-center justify-between gap-3">
            <p class="text-z-sm text-z-text-secondary">
              每账号 3 道挑战 · 本次 {{ targets.length }} 个账号 / {{ targets.length * 3 }} 次请求，失败重试另计
            </p>
            <div class="flex gap-2">
              <ZButton v-if="running.length" :disabled="busy" @click="cancel()">
                <Square class="size-4" />停止当前范围
              </ZButton>
              <ZButton type="primary" :disabled="busy || !ready || groupMissing || !key || !model || !targets.length" @click="run()">
                <Fingerprint class="size-4" />{{ selected.length ? '检测所选账号' : '检测当前范围' }}
              </ZButton>
            </div>
          </div>
        </ZCard>
        <div v-if="error || snapshot.storageError" class="rounded-z bg-z-error-container p-3 text-z-sm text-z-error-on-container" role="alert">
          {{ error || snapshot.storageError }}
        </div>
        <p v-if="notice" class="text-z-sm text-z-text-secondary" role="status">
          {{ notice }}
        </p>
        <ZCard>
          <div class="mb-4 flex flex-wrap items-center justify-between gap-3">
            <div class="flex items-center gap-3">
              <ZCheckbox :model-value="available.length > 0 && available.every(a => selected.includes(a.id))" :indeterminate="selected.length > 0 && selected.length < available.length" :disabled="!available.length" label="选择当前范围" @change="selectAll" /><span class="text-z-sm text-z-text-tertiary">{{ visible.length }} 个账号</span>
            </div>
            <div class="flex flex-wrap gap-2">
              <ZButton size="small" :disabled="loading" @click="refresh">
                <RefreshCw class="size-4" />刷新
              </ZButton>
              <ZButton size="small" :disabled="busy || !visible.some(a => a.records.length) || !!running.length" @click="askClear(false)">
                <Trash2 class="size-4" />清空当前范围
              </ZButton>
              <ZButton size="small" variant="link" :disabled="busy || !snapshot.accounts.some(a => a.records.length) || snapshot.accounts.some(a => a.running)" @click="askClear(true)">
                清空全部记录
              </ZButton>
            </div>
          </div>
          <p v-if="loading" class="py-12 text-center text-z-text-secondary" role="status">
            正在读取账号与历史记录…
          </p>
          <div v-else-if="!visible.length" class="flex flex-col items-center gap-3 py-12 text-z-text-secondary">
            <Fingerprint class="size-10" /><p>当前范围没有 Codex 账号</p>
          </div>
          <div v-else class="space-y-2">
            <article v-for="account in visible" :key="account.id" class="rounded-z bg-z-fill-quaternary p-4">
              <div class="grid grid-cols-1 items-center gap-4 lg:grid-cols-[minmax(12rem,1fr)_minmax(12rem,1fr)_auto]">
                <div class="flex min-w-0 items-center gap-3">
                  <ZCheckbox :model-value="selected.includes(account.id)" :disabled="!account.enabled || !!account.running" :aria-label="`选择 ${account.name}`" @change="select(account.id, $event)" /><div class="min-w-0">
                    <p class="break-words font-semibold">
                      {{ account.name }}
                    </p><p class="mt-1 text-z-xs text-z-text-tertiary">
                      {{ account.enabled ? '已启用' : '已停用' }} · {{ account.records.length }} 条记录
                    </p>
                  </div>
                </div>
                <div v-if="account.running" class="text-z-primary">
                  <p class="font-semibold">
                    {{ account.running.cancelling ? '正在停止' : account.running.status === 'queued' ? '等待执行' : '正在检测' }} · {{ account.running.done }} / 3
                  </p><p class="mt-1 font-mono text-z-xs text-z-text-secondary">
                    {{ account.running.model }}
                  </p>
                </div>
                <div v-else>
                  <p class="break-all font-semibold" :class="tones[outcome(account.records.at(-1), snapshot.aliases).tone]">
                    {{ outcome(account.records.at(-1), snapshot.aliases).label }} <span v-if="account.records.at(-1)?.reference_covered !== false && account.records.at(-1)?.attribution?.probability != null" class="ml-2 font-mono">{{ percent(account.records.at(-1)?.attribution?.probability) }}</span>
                  </p><p class="mt-1 text-z-xs text-z-text-secondary">
                    {{ outcome(account.records.at(-1), snapshot.aliases).detail }}
                  </p><p v-if="account.records.length" class="mt-1 font-mono text-z-xs text-z-text-tertiary">
                    {{ account.records.at(-1)?.model }}
                  </p>
                </div>
                <div class="flex flex-wrap gap-2">
                  <ZButton v-if="account.running" size="small" :disabled="busy || account.running.cancelling" @click="cancel([account.id])">
                    停止
                  </ZButton><ZButton v-else size="small" :disabled="busy || !ready || groupMissing || !account.enabled || !key || !model" @click="run([account.id])">
                    检测
                  </ZButton><ZButton size="small" :disabled="!account.records.length" :aria-expanded="expanded.includes(account.id)" @click="expand(account.id)">
                    历史<ChevronDown class="size-4" :class="{ 'rotate-180': expanded.includes(account.id) }" />
                  </ZButton>
                </div>
              </div>
              <div v-if="expanded.includes(account.id)" class="mt-4 space-y-2">
                <div v-for="record in [...account.records].reverse()" :key="record.id" class="flex flex-wrap items-center justify-between gap-3 rounded-z bg-z-bg-container p-3 text-z-sm">
                  <div>
                    <p class="break-all font-mono">
                      {{ record.model }} → {{ outcome(record, snapshot.aliases).label }} {{ record.reference_covered === false || record.attribution?.probability == null ? '' : percent(record.attribution.probability) }}
                    </p><p class="mt-1 text-z-xs text-z-text-tertiary">
                      {{ record.inspection ? '巡检' : '手动' }} · {{ timestamp(record.time) }} · {{ (record.duration_ms / 1000).toFixed(1) }} 秒 · {{ outcome(record, snapshot.aliases).detail }}
                    </p>
                  </div>
                  <ZButton size="small" variant="link" :disabled="busy" @click="showDetail(account.id, record.id)">
                    查看详情
                  </ZButton>
                </div>
              </div>
            </article>
          </div>
        </ZCard>
        <p class="text-z-xs leading-relaxed text-z-text-tertiary">
          每账号保留最近 20 次检测。归因概率仅比较参考库内候选，不能证明模型身份。gpt-6-astra 与 gpt-6.1-sol 视为同一模型。检测使用完整 Codex 上下文，每次约 1.4 万输入 Token；关闭页面后已提交任务继续运行，可重新打开停止。
        </p>
      </div>
      <RecordDetail v-model="detailOpen" :record="detail" :aliases="snapshot.aliases" />
      <ZDialog v-model="confirmClear" title="清空检测记录" description="此操作仅删除插件历史，不修改任何账号" width="28rem">
        <p>确定清空 {{ clearIds.length }} 个账号的检测记录？</p>
        <template #footer>
          <ZButton @click="confirmClear = false">
            取消
          </ZButton><ZButton type="danger" :disabled="busy" @click="clear">
            确认清空
          </ZButton>
        </template>
      </ZDialog>
    </main>
  </ZConfigProvider>
</template>
