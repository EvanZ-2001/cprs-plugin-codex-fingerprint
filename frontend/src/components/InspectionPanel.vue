<script setup lang="ts">
import type { InspectionPlan, InspectionSnapshot, PlanForm, Snapshot } from '../api/types'
import { ZButton, ZCard, ZCheckbox, ZDialog, ZSelect } from '@codex-proxy/ui'
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { api } from '../api'
import { effortLabel, entryDescription } from '../presenter'
import EffortSelect from './EffortSelect.vue'
import VerdictLabel from './VerdictLabel.vue'

const props = defineProps<{ snapshot: Snapshot }>()
const emit = defineEmits<{ detail: [account: string, record: string] }>()
const previousRules: Record<number, string> = { 1: '85% 门槛', 2: '95% 门槛' }
const state = ref<InspectionSnapshot>({ plans: [], keyScopes: {}, rounds: [], version: null, telegram: { enabled: false, configured: false, proxyMode: 'direct', error: null } })
const defaults = (): PlanForm => ({ id: null, name: '', clientKeyId: '', model: '', reasoningEffort: null, intervalHours: 6, concurrency: 1, notify: true })
const form = ref<PlanForm>(defaults())
const editing = ref(false)
const busy = ref(false)
const error = ref('')
const notice = ref('')
const models = ref<string[]>([])
const groups = ref<string[]>([])
const modelLoading = ref(false)
const expanded = ref('')
const confirmation = ref<{ id: string, action: string, title: string, text: string, roundId?: string } | null>(null)
const confirmOpen = computed({ get: () => !!confirmation.value, set: (open: boolean) => {
  if (!open)
    confirmation.value = null
} })
let timer: ReturnType<typeof setTimeout> | undefined
let stopped = false
let epoch = 0
const format = (s: number | null) => s ? new Date(s * 1000).toLocaleString('zh-CN', { hour12: false }) : '—'
const groupNames = (ids: string[]) => ids.map(id => props.snapshot.groups.find(g => g.id === id)?.name || id).join('、') || '没有显式分组'
const targetCount = computed(() => props.snapshot.accounts.filter(a => a.enabled && a.groupIds.some(id => groups.value.includes(id))).length)
const labels: { [key: string]: string } = { running: '执行中', stopping: '正在停止', completed: '已完成', paused: '已暂停', interrupted: '已中断', cancelled: '已停止', queued: '等待结果', failed: '失败', disabled: '账号停用', busy: '账号正在检测', sent: '已发送', pending: '等待发送', sending: '发送中', unknown: '发送结果未知', not_needed: '无需通知' }
async function refresh() {
  state.value = await api.inspection()
}
async function poll() {
  try {
    await refresh()
  }
  catch (e) { error.value = e instanceof Error ? e.message : '巡检数据读取失败' }
  if (!stopped)
    timer = setTimeout(poll, 5000)
}
async function perform(task: () => Promise<unknown>, message: string) {
  if (busy.value)
    return
  busy.value = true
  error.value = ''
  notice.value = ''
  try {
    await task()
    notice.value = message
    await refresh()
  }
  catch (e) {
    error.value = e instanceof Error ? e.message : '操作失败'
    await refresh().catch(() => {})
  }
  finally { busy.value = false }
}
watch(() => form.value.clientKeyId, async (key) => {
  const current = ++epoch
  models.value = []
  groups.value = []
  if (!key)
    return
  modelLoading.value = true
  try {
    const [m, scope] = await Promise.all([api.models(key), api.keyScope(key)])
    if (current !== epoch || stopped)
      return
    models.value = m.models
    groups.value = scope.groupIds
    if (!m.models.includes(form.value.model))
      form.value.model = m.models.includes('gpt-6.1-sol') ? 'gpt-6.1-sol' : m.models[0] || ''
  }
  catch (e) {
    if (current === epoch)
      error.value = e instanceof Error ? e.message : 'Key范围读取失败'
  }
  finally {
    if (current === epoch)
      modelLoading.value = false
  }
})
function edit(plan?: InspectionPlan) {
  form.value = plan ? { id: plan.id, name: plan.name, clientKeyId: plan.clientKeyId, model: plan.model, reasoningEffort: plan.reasoningEffort ?? null, intervalHours: plan.intervalHours, concurrency: plan.concurrency, notify: plan.notify } : defaults()
  editing.value = true
  error.value = ''
}
function save() {
  return perform(async () => {
    await api.savePlan({ ...form.value, expectedVersion: state.value.version })
    editing.value = false
  }, '计划已保存。新计划默认暂停；启用后按间隔开始。')
}
const act = (id: string, action: string, roundId?: string) => perform(() => api.planAction(id, action, state.value.version, roundId), action === 'run' ? '已提交本轮巡检，关闭页面后继续执行。' : '操作已完成。')
async function confirmed() {
  const c = confirmation.value
  confirmation.value = null
  if (c)
    await act(c.id, c.action, c.roundId)
}
onMounted(poll)
onBeforeUnmount(() => {
  stopped = true
  epoch++
  clearTimeout(timer)
})
</script>

<template>
  <div class="flex flex-col gap-4">
    <div v-if="error || snapshot.storageError" class="rounded-z bg-z-error-container p-3 text-z-sm text-z-error-on-container" role="alert">
      {{ error || snapshot.storageError }}
    </div>
    <p v-if="notice" class="text-z-sm text-z-text-secondary" role="status">
      {{ notice }}
    </p>
    <ZCard>
      <div class="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 class="font-semibold">
            定时巡检
          </h2>
          <p class="mt-2 text-z-sm text-z-text-secondary">
            跟随执行 Key 的全部显式分组，跨组账号每轮只测一次。新增或移除分组在下一轮生效。
          </p>
          <p class="mt-1 text-z-xs text-z-text-tertiary">
            每账号一轮 3 道挑战，约 4.2 万输入 Token，输出和重试另计。关闭页面后继续；重启不补跑错过的轮次。
          </p>
        </div>
        <ZButton type="primary" :disabled="busy || state.plans.length >= 20" @click="edit()">
          新建计划
        </ZButton>
      </div>
      <div v-if="editing" class="mt-5 space-y-4 rounded-z bg-z-fill-quaternary p-4">
        <h3 class="font-semibold">
          {{ form.id ? '编辑计划' : '新建计划' }}
        </h3>
        <div class="grid gap-4 sm:grid-cols-2">
          <label for="inspection-plan-name" class="space-y-2 text-z-sm"><span>计划名称</span><input id="inspection-plan-name" v-model="form.name" maxlength="80" class="inspection-input" placeholder="例如：订阅账号巡检"></label>
          <div>
            <p class="mb-2 text-z-sm">
              执行 Key
            </p><ZSelect v-model="form.clientKeyId" :options="snapshot.keys.filter(k => k.enabled).map(k => ({ value: k.id, label: k.name }))" aria-label="巡检执行Key" />
          </div>
          <div>
            <p class="mb-2 text-z-sm">
              请求模型
            </p><ZSelect v-model="form.model" :options="models.map(m => ({ value: m, label: m }))" :disabled="modelLoading" aria-label="巡检模型" />
          </div>
          <div>
            <p class="mb-2 text-z-sm">
              思考强度
            </p><EffortSelect v-model="form.reasoningEffort" aria-label="巡检思考强度" />
          </div>
          <label for="inspection-interval" class="space-y-2 text-z-sm"><span>间隔（小时）</span><input id="inspection-interval" v-model.number="form.intervalHours" type="number" min="1" max="720" class="inspection-input"></label>
          <div>
            <p class="mb-2 text-z-sm">
              每账号并发
            </p><ZSelect v-model="form.concurrency" :options="[1, 2, 3].map(value => ({ value, label: `${value}` }))" aria-label="巡检每账号并发" />
          </div>
          <ZCheckbox v-model="form.notify" label="降智、降智后恢复一致或巡检中断时通知" />
        </div>
        <p class="text-z-sm text-z-text-secondary">
          当前分组：{{ groupNames(groups) }} · 目录内 {{ targetCount }} 个启用账号，实际执行以 Key 权限为准。
        </p>
        <p v-if="form.id" class="text-z-xs text-z-text-tertiary">
          只改思考强度时按原定时间执行，其他编辑会重新计算间隔。更换 Key、模型或强度后，从下一轮重新比较恢复状态。
        </p>
        <div class="flex gap-2">
          <ZButton type="primary" :disabled="busy || modelLoading || !form.name.trim() || !form.model || !groups.length" @click="save">
            保存计划
          </ZButton><ZButton @click="editing = false">
            取消编辑
          </ZButton>
        </div>
      </div>
      <p v-if="!state.plans.length" class="py-8 text-center text-z-text-secondary">
        暂无巡检计划。创建后可先立即巡检，再启用定时执行。
      </p>
      <article v-for="p in state.plans" :key="p.id" class="mt-4 rounded-z border border-z-border p-4">
        <div class="flex flex-wrap justify-between gap-3">
          <div>
            <h3 class="font-semibold">
              {{ p.name }} · {{ p.enabled ? '已启用' : '已暂停' }}
            </h3><p class="mt-1 text-z-sm text-z-text-secondary">
              {{ snapshot.keys.find(k => k.id === p.clientKeyId)?.name || 'Key已不存在' }} · {{ p.model }} · 请求思考强度 {{ effortLabel(p.reasoningEffort) }} · 每 {{ p.intervalHours }} 小时 · {{ p.notify ? '通知开启' : '通知关闭' }}
            </p><p class="mt-1 text-z-xs">
              当前分组：{{ groupNames(state.keyScopes[p.clientKeyId]?.groupIds || []) }} · 下次执行：{{ p.enabled ? format(p.nextAt) : '暂停中' }}{{ p.activeRound ? ' · 本轮执行中' : '' }}
            </p>
          </div>
          <div class="flex flex-wrap gap-2">
            <ZButton size="small" :disabled="busy" @click="act(p.id, p.enabled ? 'pause' : 'enable')">
              {{ p.enabled ? '暂停计划' : '启用计划' }}
            </ZButton>
            <ZButton size="small" :disabled="busy || !!p.activeRound" @click="confirmation = { id: p.id, action: 'run', title: '立即巡检', text: '将检测此Key所有显式分组内的可用账号，并消耗模型额度。继续？' }">
              立即巡检
            </ZButton>
            <ZButton v-if="p.activeRound" size="small" :disabled="busy" @click="confirmation = { id: p.id, action: 'stop', title: '停止本轮', text: '取消本轮等待及正在执行的检测，已完成结果保留。定时计划的开关保持当前状态。' }">
              停止本轮
            </ZButton>
            <ZButton size="small" :disabled="busy || !!p.activeRound" @click="edit(p)">
              编辑
            </ZButton>
            <ZButton size="small" :disabled="busy || !!p.activeRound" @click="confirmation = { id: p.id, action: 'delete', title: '删除计划', text: '删除该计划及巡检轮次摘要；账号检测历史保留。' }">
              删除
            </ZButton>
          </div>
        </div>
        <p v-if="p.pausedReason" class="mt-2 text-z-sm text-z-warning">
          {{ p.pausedReason }}
        </p>
      </article>
      <p v-if="state.plans.length" class="mt-3 text-z-xs text-z-text-tertiary">
        暂停计划只停止后续触发；结束当前检测请使用“停止本轮”。
      </p>
    </ZCard>
    <ZCard>
      <h2 class="font-semibold">
        Telegram 通知
      </h2>
      <p class="mt-2 text-z-sm">
        {{ state.telegram.enabled ? '已开启' : '未开启' }} · {{ state.telegram.configured ? '凭据已填写' : '凭据待填写' }} · {{ state.telegram.proxyMode === 'proxy' ? '指定代理' : '直连' }}
      </p>
      <p class="mt-2 text-z-sm text-z-text-secondary">
        在「插件管理 → Codex 指纹检测 → 设置」填写 Bot Token、Chat ID、可选话题 ID 和代理。指定代理失败时不会改为直连。
      </p>
      <p class="mt-1 text-z-xs text-z-text-tertiary">
        只有降智视为异常，每次降智和首次恢复一致时通知。路由会静默结束异常，之后恢复一致也不通知。疑似灰测结果仅写入历史。巡检中断仍会通知。
      </p>
      <p v-if="state.telegram.error" class="mt-2 text-z-sm text-z-error">
        {{ state.telegram.error }}
      </p>
      <ZButton class="mt-3" :disabled="busy || !state.telegram.enabled || !state.telegram.configured" @click="perform(api.checkTelegram, 'Telegram Bot 和目标聊天连接检查通过。')">
        检查 Telegram 连接
      </ZButton>
    </ZCard>
    <ZCard>
      <h2 class="font-semibold">
        巡检历史
      </h2>
      <p class="mt-1 text-z-xs text-z-text-tertiary">
        每个计划保留最近 20 轮的原始结论。打开检测详情可查看账号最近 40 次按当前规则评估的结果。
      </p>
      <p v-if="!state.rounds.length" class="py-8 text-center text-z-text-secondary">
        尚无巡检记录
      </p>
      <article v-for="r in [...state.rounds].sort((a, b) => b.startedAt - a.startedAt)" :key="r.id" class="mt-3 rounded-z bg-z-fill-quaternary p-4">
        <div class="flex flex-wrap justify-between gap-3">
          <div>
            <p class="font-semibold">
              {{ r.planName }} · {{ labels[r.status] || r.status }}
              <span v-if="(r.ruleVersion ?? 0) < 3" class="text-z-xs font-normal text-z-text-secondary">（{{ previousRules[r.ruleVersion ?? 0] ?? '旧规则' }}）</span>
              <span v-if="r.referenceCovered === false"> · 参考库未收录请求模型</span>
            </p><p class="mt-1 text-z-xs text-z-text-secondary">
              {{ format(r.startedAt) }} · {{ r.trigger === 'scheduled' ? '定时' : '立即巡检' }} · 请求思考强度 {{ effortLabel(r.reasoningEffort) }} · {{ r.entries.length }} 个账号 · 通知{{ labels[r.notification.status] || '未发送' }}
            </p>
          </div><ZButton size="small" :aria-expanded="expanded === r.id" @click="expanded = expanded === r.id ? '' : r.id">
            {{ expanded === r.id ? '收起' : '展开结果' }}
          </ZButton>
        </div>
        <p v-if="r.error" class="mt-2 text-z-sm text-z-warning">
          {{ r.error }}
        </p>
        <div v-if="expanded === r.id" class="mt-3 space-y-3">
          <p class="text-z-xs text-z-text-secondary">
            本轮分组：{{ groupNames(r.groupIds) }} · 模型：{{ r.model }} · 结束：{{ format(r.finishedAt) }}
          </p>
          <p v-if="r.notification.error" class="text-z-sm text-z-warning">
            {{ r.notification.error }}
          </p>
          <ZButton v-if="r.canRetry" size="small" :disabled="busy" @click="confirmation = { id: r.planId, action: 'retry', roundId: r.id, title: '重试通知', text: '只重发本轮摘要，不重新检测。若之前发送结果未知，请先核对Telegram是否已经收到。' }">
            重试通知
          </ZButton>
          <div v-for="e in r.entries" :key="e.accountId" class="flex flex-wrap items-center justify-between gap-2 border-t border-z-border pt-3">
            <div>
              <p class="text-z-sm">
                {{ e.name }} · <VerdictLabel :verdict="e.status" /><span v-if="e.recovered"> · 恢复一致</span>
              </p><p v-if="entryDescription(e)" class="break-all text-z-xs text-z-text-secondary">
                {{ entryDescription(e) }}
              </p>
            </div><ZButton v-if="!['queued', 'busy', 'disabled'].includes(e.status) && snapshot.accounts.some(a => a.id === e.accountId && a.records.some(r => r.id === e.recordId))" size="small" @click="emit('detail', e.accountId, e.recordId)">
              检测详情
            </ZButton>
          </div>
        </div>
      </article>
    </ZCard>
    <ZDialog v-model="confirmOpen" :title="confirmation?.title || ''">
      <p class="text-z-sm">
        {{ confirmation?.text }}
      </p>
      <template #footer>
        <ZButton @click="confirmation = null">
          取消
        </ZButton><ZButton type="primary" :disabled="busy" @click="confirmed">
          确认
        </ZButton>
      </template>
    </ZDialog>
  </div>
</template>

<style scoped>
.inspection-input {
  display: block;
  width: 100%;
  border: 1px solid var(--z-color-border, #8886);
  border-radius: 6px;
  padding: 8px 10px;
  color: inherit;
  background: transparent;
}
.inspection-input:focus-visible {
  outline: 2px solid var(--z-color-primary, #517ae4);
  outline-offset: 2px;
}
</style>
