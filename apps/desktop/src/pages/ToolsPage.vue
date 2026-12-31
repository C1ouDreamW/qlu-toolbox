<script setup lang="ts">
import { ref, computed } from 'vue'
import { Search, FileSpreadsheet, Calculator, CalendarDays, BookOpenCheck, ArrowUpRight } from 'lucide-vue-next'
import PageHeader from '@/components/PageHeader.vue'
import type { BootstrapData, PageName, ToolManifest } from '@/types'

const props = defineProps<{ data: BootstrapData }>()
const emit = defineEmits<{ navigate: [page: PageName] }>()
const query = ref('')
const tools = computed(() => (props.data.tools || [props.data.tool]).filter(tool =>
  !query.value || `${tool.name}${tool.description}`.toLowerCase().includes(query.value.toLowerCase()),
))
const pageFor = (tool: ToolManifest): PageName =>
  tool.id === 'gpa-calculator' ? 'gpa' : tool.id === 'schedule' ? 'schedule' : tool.id === 'credit-report' ? 'credit' : 'grade'
</script>

<template>
  <div class="page">
    <PageHeader title="全部工具">
      <label class="search-box"><Search :size="18" /><input v-model="query" placeholder="搜索工具…" /></label>
    </PageHeader>
    <div class="tool-grid">
      <article v-for="tool in tools" :key="tool.id" class="tool-card featured" @click="emit('navigate', pageFor(tool))">
        <div class="tool-card-top">
          <div class="tool-icon large excel">
            <CalendarDays v-if="tool.id === 'schedule'" :size="25" />
            <Calculator v-else-if="tool.id === 'gpa-calculator'" :size="25" />
            <BookOpenCheck v-else-if="tool.id === 'credit-report'" :size="25" />
            <FileSpreadsheet v-else :size="25" />
          </div>
        </div>
        <h2>{{ tool.name }}</h2><p>{{ tool.description }}</p>
        <button>打开工具 <ArrowUpRight :size="17" /></button>
      </article>
    </div>
  </div>
</template>
