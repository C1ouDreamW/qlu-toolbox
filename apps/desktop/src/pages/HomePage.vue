<script setup lang="ts">
import { ArrowRight, FileSpreadsheet, Clock3 } from 'lucide-vue-next'
import PageHeader from '@/components/PageHeader.vue'
import StatusPill from '@/components/StatusPill.vue'
import type { BootstrapData, PageName } from '@/types'

const props = defineProps<{ data: BootstrapData }>()
const api = window.lumatile
const emit = defineEmits<{ navigate: [page: PageName] }>()
const formatTime = (value: string) => value ? new Intl.DateTimeFormat('zh-CN', { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit' }).format(new Date(value)) : '—'
</script>

<template>
  <div class="page home-page">
    <PageHeader title="今天想完成什么？" />
    <section class="hero-card">
      <div class="hero-glow" />
      <div class="hero-copy"><h2>分项成绩，一键整理导出</h2><p>在教务系统手动登录后，本地校验并导出 Excel。</p><button class="hero-button" @click="emit('navigate', 'grade')">开始导出 <ArrowRight :size="18" /></button></div>
    </section>
    <div class="section-heading"><div><h2>最近任务</h2></div><button class="text-button" @click="emit('navigate', 'tasks')">查看全部 <ArrowRight :size="15" /></button></div>
    <section v-if="data.tasks.length" class="recent-list">
      <article v-for="task in data.tasks.slice(0, 4)" :key="task.id" class="recent-row"><div class="tool-icon excel"><FileSpreadsheet :size="20" /></div><div class="recent-main"><strong>{{ task.tool_name }}</strong><span>{{ task.summary }}</span></div><StatusPill :status="task.status" /><span class="recent-time"><Clock3 :size="14" /> {{ formatTime(task.created_at) }}</span><button v-if="task.result_path" class="icon-arrow" title="打开结果" @click="api.openPath(task.result_path)"><ArrowRight :size="17" /></button></article>
    </section>
    <section v-else class="empty-card"><div class="empty-icon"><Clock3 :size="25" /></div><h3>还没有任务记录</h3></section>
  </div>
</template>
