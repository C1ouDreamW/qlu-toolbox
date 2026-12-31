<script setup lang="ts">
import { computed, onBeforeUnmount, reactive, ref, watch } from 'vue'
import { Bug, CheckCircle2, Lightbulb, LockKeyhole, Send, X } from 'lucide-vue-next'
import { DIAGNOSTIC_CONSENT, DIAGNOSTIC_RANGE_LABELS, DIAGNOSTIC_RANGES, DiagnosticDraft, formatDiagnosticBytes, type DiagnosticRange } from '@lumatile/contracts'
import { createDiagnosticSender, diagnosticCooldown, submitFeedback } from './feedback'
import { mobileDiagnostics } from './diagnostics'

const props = defineProps<{ version: string; nativeAndroid: boolean }>()
const emit = defineEmits<{ close: [] }>()
const type = ref<'bug' | 'suggestion'>('bug')
const content = ref('')
const contact = ref('')
const submitting = ref(false)
const error = ref('')
const feedbackId = ref('')
const diagnostics = reactive(new DiagnosticDraft({
  ...mobileDiagnostics, cooldown: diagnosticCooldown,
  send: createDiagnosticSender(props.version, mobileDiagnostics.valid),
}))
defineExpose({ submitting })
const timer = window.setInterval(() => { diagnostics.now = Date.now() }, 1000)
if (props.nativeAndroid) void diagnostics.loadCooldown()
onBeforeUnmount(() => { window.clearInterval(timer); diagnostics.close() })
watch([type, content, contact], () => diagnostics.edited(), { flush: 'sync' })
const canSubmit = computed(() => content.value.trim().length >= 2 && !submitting.value &&
  (!diagnostics.attached || Boolean(diagnostics.info?.count && !diagnostics.saving && !diagnostics.remaining)))
const localTime = (value?: string) => value ? new Date(value).toLocaleString('zh-CN', { hour12: false }) : '—'

function selectRange(event: Event) {
  diagnostics.changeRange(Number((event.target as HTMLSelectElement).value) as DiagnosticRange)
}

async function submit() {
  if (!canSubmit.value) return
  submitting.value = true
  error.value = ''
  try {
    const input = {
      type: type.value,
      content: content.value.trim(),
      contact: contact.value.trim(),
    }
    if (diagnostics.attached) {
      feedbackId.value = await diagnostics.send(input) ?? ''
    } else {
      feedbackId.value = (await submitFeedback(input, props.version)).id
    }
    if (feedbackId.value) diagnostics.close()
  } catch (reason) {
    error.value = reason instanceof Error ? reason.message : '暂时无法发送，请稍后再试'
  } finally {
    submitting.value = false
  }
}
</script>

<template>
  <div class="feedback-backdrop" @click.self="!submitting && emit('close')">
    <section class="feedback-dialog" role="dialog" aria-modal="true" aria-labelledby="feedback-title">
      <span class="sheet-handle" aria-hidden="true" />
      <button class="feedback-close" aria-label="关闭" :disabled="submitting" @click="emit('close')"><X /></button>
      <div v-if="feedbackId" class="feedback-success">
        <span><CheckCircle2 /></span>
        <h1 id="feedback-title">已经收到，谢谢你</h1>
        <p>反馈编号 {{ feedbackId }}，我们会认真查看。</p>
        <button class="primary" @click="emit('close')">完成</button>
      </div>
      <form v-else @submit.prevent="submit">
        <p class="eyebrow">FEEDBACK</p>
        <h1 id="feedback-title">反馈与建议</h1>
        <p class="feedback-lead">哪里不顺手？一句话也可以。</p>
        <div class="feedback-types" role="group" aria-label="反馈类型">
          <button type="button" :class="{ active: type === 'bug' }" :aria-pressed="type === 'bug'" :disabled="submitting" @click="type = 'bug'">
            <Bug /><span><strong>遇到问题</strong><small>功能异常或结果不对</small></span>
          </button>
          <button type="button" :class="{ active: type === 'suggestion' }" :aria-pressed="type === 'suggestion'" :disabled="submitting" @click="type = 'suggestion'">
            <Lightbulb /><span><strong>有个想法</strong><small>希望增加或改进功能</small></span>
          </button>
        </div>
        <label class="feedback-field">
          <span>反馈内容</span>
          <textarea v-model="content" maxlength="2000" :disabled="submitting" :placeholder="type === 'bug' ? '例如：导入课表后，周三的课程没有显示' : '例如：希望可以给不同课表设置不同颜色'" />
          <small>{{ content.length }}/2000</small>
        </label>
        <label class="feedback-field compact">
          <span>联系方式 <em>选填</em></span>
          <input v-model="contact" maxlength="120" :disabled="submitting" placeholder="QQ 或邮箱，方便需要时与你确认" />
        </label>
        <div class="feedback-privacy"><LockKeyhole /><span>将附带 Android 和版本 {{ version }}。请勿填写姓名、学号、账号、密码、验证码或成绩。</span></div>
        <fieldset v-if="nativeAndroid" class="feedback-diagnostics" :disabled="submitting || diagnostics.saving">
          <legend>本机诊断日志</legend>
          <div class="diagnostic-actions">
            <select aria-label="诊断日志范围" :value="diagnostics.range" :disabled="diagnostics.loading" @change="selectRange">
              <option v-for="range in DIAGNOSTIC_RANGES" :key="range" :value="range">{{ DIAGNOSTIC_RANGE_LABELS[range] }}</option>
            </select>
            <button type="button" :disabled="diagnostics.loading" @click="diagnostics.preview()">{{ diagnostics.loading ? '读取中…' : (diagnostics.snapshot ? '刷新预览' : '离线预览') }}</button>
            <button type="button" :disabled="!diagnostics.info?.count" @click="diagnostics.save()">{{ diagnostics.saving ? '保存中…' : '保存 JSON' }}</button>
          </div>
          <p v-if="diagnostics.info">{{ diagnostics.info.count }} 条 · {{ formatDiagnosticBytes(diagnostics.info.bytes) }} <span v-if="diagnostics.info.truncated">· 已截断，优先保留异常及其上下文</span></p>
          <details v-if="diagnostics.info?.count">
            <summary>实际范围：{{ localTime(diagnostics.info.start) }} — {{ localTime(diagnostics.info.end) }}</summary>
            <pre tabindex="0" aria-label="诊断事件预览">{{ diagnostics.previewText }}</pre>
          </details>
          <label><input v-model="diagnostics.attached" type="checkbox" :disabled="!diagnostics.info?.count"> 随反馈附带诊断日志</label>
          <p>{{ DIAGNOSTIC_CONSENT }}</p>
          <p v-if="diagnostics.remaining" role="status">诊断发送还需等待 {{ diagnostics.remaining }} 秒，期间仍可只发文字。</p>
          <p v-if="diagnostics.message" role="status">{{ diagnostics.message }}</p>
          <p v-if="diagnostics.error" class="feedback-error" role="alert">{{ diagnostics.error }}</p>
        </fieldset>
        <div v-if="error" class="feedback-error">{{ error }}</div>
        <button class="primary" type="submit" :disabled="!canSubmit"><Send />{{ submitting ? '正在发送…' : '发送反馈' }}</button>
      </form>
    </section>
  </div>
</template>
