<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue'
import { MANUAL_CHECK_HINT } from '@lumatile/academic-core'
import { formatDiagnosticBytes, type DiagnosticSettings } from '@lumatile/contracts'
import {
  FolderOpen, Monitor, Moon, Sun, RefreshCw, Shield, Database, Trash2,
  ExternalLink, Save,
  CalendarDays, Home, History,
} from 'lucide-vue-next'
import BaseModal from '@/components/BaseModal.vue'
import PageHeader from '@/components/PageHeader.vue'
import { appStore } from '@/store'
import { desktopDiagnostics } from '@/diagnostics'
import type { BootstrapData, Settings } from '@/types'

const props = defineProps<{
  data: BootstrapData
  checkingUpdate: boolean
  updateResult: 'current' | 'failed' | 'cooldown' | null
}>()
const api = window.lumatile
const emit = defineEmits<{ 'check-update': []; 'open-download-page': [] }>()
const form = reactive<Settings>({ ...props.data.settings })
const pendingClear = ref<'clearProfiles' | 'clearDiagnostics' | null>(null)
const clearing = ref(false)
const diagnostics = ref<DiagnosticSettings | null>(null)
const changingDiagnostics = ref(false)
const diagnosticError = ref('')
onMounted(async () => {
  try { diagnostics.value = await desktopDiagnostics.settings() }
  catch { diagnosticError.value = '无法读取本机诊断设置。' }
})

async function toggleDiagnostics() {
  if (!diagnostics.value || changingDiagnostics.value || clearing.value) return
  changingDiagnostics.value = true
  try {
    diagnostics.value = await desktopDiagnostics.setEnabled(!diagnostics.value.enabled)
    diagnosticError.value = ''
  } catch { diagnosticError.value = '更新诊断设置失败。' }
  finally { changingDiagnostics.value = false }
}

async function browse() {
  const selected = await window.lumatile.selectDirectory(form.default_output_dir)
  if (selected) form.default_output_dir = selected
}
async function save() { await appStore.saveSettings({ ...form }) }
function clear(kind: NonNullable<typeof pendingClear.value>) {
  pendingClear.value = kind
}
async function confirmClear() {
  const kind = pendingClear.value
  if (!kind || clearing.value) return
  const label = kind === 'clearProfiles' ? '教务登录状态' : '本机诊断日志'
  clearing.value = true
  try {
    if (kind === 'clearDiagnostics') {
      diagnostics.value = await desktopDiagnostics.clear()
      diagnosticError.value = ''
    } else await window.lumatile.invoke(kind)
    pendingClear.value = null
    appStore.notify(`${label}已清除`, 'success')
  } catch (error) {
    appStore.notify(error instanceof Error ? error.message : String(error), 'error')
  } finally {
    clearing.value = false
  }
}
function openDataLocation(key: 'settings' | 'tasks' | 'schedules') {
  const target = props.data.paths[key]
  return api.showItem(target)
}
</script>

<template>
  <div class="page settings-page">
    <PageHeader eyebrow="PREFERENCES" title="设置" description="按照你的习惯调整工具箱。">
      <button class="primary-button save-top" @click="save"><Save :size="17" /> 保存更改</button>
    </PageHeader>

    <section class="settings-section">
      <div class="settings-title"><Monitor :size="20" /><div><h2>通用</h2><p>外观、文件保存和登录偏好</p></div></div>
      <div class="settings-card">
        <div class="setting-row"><div><strong>默认保存位置</strong><span>导出的 Excel 文件会优先保存到这里</span></div><div class="path-picker"><input v-model="form.default_output_dir" /><button class="secondary-button" @click="browse"><FolderOpen :size="16" /> 选择</button></div></div>
        <div class="setting-row"><div><strong>界面主题</strong><span>更改会在保存后立即生效</span></div><div class="segmented theme-segments"><button :class="{active:form.theme==='light'}" @click="form.theme='light'"><Sun :size="15" />浅色</button><button :class="{active:form.theme==='dark'}" @click="form.theme='dark'"><Moon :size="15" />深色</button><button :class="{active:form.theme==='system'}" @click="form.theme='system'"><Monitor :size="15" />跟随系统</button></div></div>
        <div class="setting-row"><div><strong>启动页</strong><span>打开应用时默认显示的页面</span></div><div class="segmented theme-segments"><button :class="{active:form.start_page==='schedule'}" @click="form.start_page='schedule'"><CalendarDays :size="15" />课表</button><button :class="{active:form.start_page==='home'}" @click="form.start_page='home'"><Home :size="15" />首页</button><button :class="{active:form.start_page==='last'}" @click="form.start_page='last'"><History :size="15" />上次页面</button></div></div>
        <label class="setting-row toggle-row"><div><strong>保留教务登录状态</strong><span>下次使用时可能无需重新登录</span></div><input v-model="form.keep_login_state" type="checkbox" class="switch" /></label>
        <div class="setting-row"><div><strong>教务采集通道</strong><span>优先通过加密保存的登录态直连后台接口，失败或过期时自动回退到教务浏览器</span></div><div class="segmented theme-segments"><button :class="{active:form.school_fetch_channel==='auto'}" @click="form.school_fetch_channel='auto'">快速接口优先</button><button :class="{active:form.school_fetch_channel==='webview'}" @click="form.school_fetch_channel='webview'">仅用教务浏览器</button></div></div>
        <label class="setting-row toggle-row"><div><strong>启动时检查更新</strong><span>{{ data.channel === 'debug' ? 'Debug 版本使用开发构建，不提供在线更新' : '检查成功后 6 小时内不再自动检查，仍可手动检查' }}</span></div><input v-model="form.check_updates" :disabled="data.channel === 'debug'" type="checkbox" class="switch" /></label>
        <label class="setting-row toggle-row"><div><strong>匿名使用统计</strong><span>正式版每天成功上报一次，仅含随机安装编号、版本、渠道和系统信息</span></div><input v-model="form.anonymous_stats" :disabled="data.channel === 'debug' || data.channel === 'alpha'" type="checkbox" class="switch" /></label>
      </div>
    </section>

    <section class="settings-section">
      <div class="settings-title"><Database :size="20" /><div><h2>数据与隐私</h2><p>查看和管理保存在本机的数据</p></div></div>
      <div class="settings-card data-card">
        <div v-for="item in [{k:'settings',n:'设置文件'},{k:'schedules',n:'课表数据'},{k:'tasks',n:'任务记录'}]" :key="item.k" class="data-row"><div><strong>{{ item.n }}</strong><span>{{ data.paths[item.k as keyof typeof data.paths] }}</span></div><button class="icon-button" title="打开位置" @click="openDataLocation(item.k as 'settings' | 'tasks' | 'schedules')"><ExternalLink :size="16" /></button></div>
        <label class="setting-row toggle-row"><div><strong>本机诊断日志</strong><span>仅保存在本机 · 最近 7 天且最多 10 MiB · {{ diagnostics?.bytes == null ? '占用不可用' : `已占 ${formatDiagnosticBytes(diagnostics.bytes)}` }}</span><span v-if="diagnosticError" role="alert">{{ diagnosticError }}</span></div><input class="switch" type="checkbox" :checked="diagnostics?.enabled" :disabled="!diagnostics || changingDiagnostics || clearing" @click.prevent="toggleDiagnostics" /></label>
        <div class="danger-zone"><button class="danger-ghost" @click="clear('clearProfiles')"><Shield :size="16" /> 清除登录状态</button><button class="danger-ghost" :disabled="changingDiagnostics" @click="clear('clearDiagnostics')"><Trash2 :size="16" /> 清除诊断日志</button></div>
      </div>
    </section>

    <section class="settings-section">
      <div class="settings-title"><RefreshCw :size="20" /><div><h2>软件更新</h2><p>当前版本 v{{ data.version }}</p></div></div>
      <div class="settings-card">
        <div class="setting-row">
          <div role="status">
            <strong v-if="checkingUpdate">正在检查更新…</strong>
            <strong v-else-if="updateResult === 'current'">已是最新版本</strong>
            <strong v-else-if="updateResult === 'cooldown'">{{ MANUAL_CHECK_HINT }}</strong>
            <strong v-else-if="updateResult === 'failed'">无法检查更新，请检查网络连接</strong>
            <strong v-else>在线更新</strong>
            <span v-if="updateResult === 'failed'">也可访问 https://lumatile.cn 下载</span>
            <span v-else-if="data.channel === 'debug'">Debug 版本不提供在线更新</span>
          </div>
          <div class="path-picker">
            <button class="secondary-button" :disabled="checkingUpdate || data.channel === 'debug'" @click="emit('check-update')"><RefreshCw :size="16" /> 检查更新</button>
            <button class="secondary-button" @click="emit('open-download-page')"><ExternalLink :size="16" /> 前往官网下载</button>
          </div>
        </div>
      </div>
    </section>

    <BaseModal
      v-if="pendingClear"
      class="modal-confirm"
      :title="pendingClear === 'clearProfiles' ? '清除教务登录状态' : '清除本机诊断日志'"
    >
      <template #icon>
        <div class="modal-confirm-icon">
          <Shield v-if="pendingClear === 'clearProfiles'" :size="22" />
          <Trash2 v-else :size="22" />
        </div>
      </template>
      <p class="modal-lead">
        {{
          pendingClear === 'clearProfiles'
            ? '清除后将移除本机保存的登录凭证与会话缓存，下次使用需重新登录教务系统。'
            : '将同时作废待发快照，不影响已导出的文件、学业数据或诊断发送的等待时间。'
        }}
      </p>
      <div class="modal-actions">
        <button class="secondary-button" :disabled="clearing" @click="pendingClear = null">取消</button>
        <button class="danger-button" :disabled="clearing" @click="confirmClear">{{ clearing ? '正在清除…' : '确认清除' }}</button>
      </div>
    </BaseModal>

  </div>
</template>
