<script setup lang="ts">
import { computed } from 'vue'
import { ChevronDown, ChevronRight } from 'lucide-vue-next'
import { formatCredit, type AcademicProgressNode } from '@lumatile/academic-core'

defineOptions({ name: 'AcademicTreeNode' })

const props = defineProps<{
  node: AcademicProgressNode
  expandedIds: Record<string, boolean>
  forceExpand?: boolean
}>()

const emit = defineEmits<{ toggle: [id: string] }>()

const hasBody = computed(() => props.node.children.length > 0 || props.node.courses.length > 0)
const isExpanded = computed(() => props.forceExpand || Boolean(props.expandedIds[props.node.id]))
const nodePercent = computed(() =>
  props.node.requiredCredits > 0
    ? Math.min(100, Math.round((props.node.earnedCredits / props.node.requiredCredits) * 100))
    : 100,
)
</script>

<template>
  <div class="m-ap-node" :class="`depth-${Math.min(node.depth, 3)}`" :data-status="node.status">
    <button
      type="button"
      class="m-ap-node-head"
      :disabled="!hasBody"
      :aria-expanded="hasBody ? isExpanded : undefined"
      @click="hasBody && emit('toggle', node.id)"
    >
      <span class="m-ap-chevron" aria-hidden="true">
        <ChevronDown v-if="hasBody && isExpanded" :size="16" />
        <ChevronRight v-else-if="hasBody" :size="16" />
      </span>
      <span class="m-ap-head-main">
        <span class="m-ap-head-line">
          <strong>{{ node.label }}</strong>
          <em v-if="node.relationLabel" class="m-ap-rel">{{ node.relationLabel }}</em>
        </span>
        <span class="m-ap-head-sub">
          已获 {{ formatCredit(node.earnedCredits) }} / {{ formatCredit(node.requiredCredits) }}
          <em v-if="node.inProgressCredits > 0"> · 在修 {{ formatCredit(node.inProgressCredits) }}</em>
        </span>
        <span v-if="node.courseGroups.length" class="m-ap-groups">
          <span v-for="group in node.courseGroups" :key="group" class="m-ap-group-chip">{{ group }}</span>
        </span>
      </span>
      <span class="m-ap-status" :data-status="node.status">{{ node.statusLabel }}</span>
    </button>

    <div v-if="node.requiredCredits > 0" class="m-ap-bar">
      <i :data-status="node.status" :style="{ width: `${nodePercent}%` }" />
    </div>

    <div v-if="hasBody && isExpanded" class="m-ap-body">
      <AcademicTreeNode
        v-for="child in node.children"
        :key="child.id"
        :node="child"
        :expanded-ids="expandedIds"
        :force-expand="forceExpand"
        @toggle="emit('toggle', $event)"
      />

      <ul v-if="node.courses.length" class="m-ap-courses">
        <li
          v-for="(course, idx) in node.courses"
          :key="`${node.id}-${course.code}-${course.termLabel}-${idx}`"
          class="m-ap-course"
          :data-status="course.status"
        >
          <div class="m-ap-course-main">
            <strong>{{ course.name }}</strong>
            <p>
              <span v-if="course.code">{{ course.code }} · </span>
              <span>{{ formatCredit(course.credit) }} 学分</span>
              <span v-if="course.groupName"> · {{ course.groupName }}</span>
              <span v-if="course.termLabel"> · {{ course.termLabel }}</span>
              <span v-else-if="course.suggestedTermLabel"> · 建议 {{ course.suggestedTermLabel }}</span>
            </p>
          </div>
          <div class="m-ap-course-right">
            <span v-if="course.score || course.maxScore" class="m-ap-score">
              {{ course.maxScore === '未开放' ? '未开放' : (course.maxScore || course.score) }}
            </span>
            <em class="m-ap-pill" :data-status="course.status">{{ course.statusLabel }}</em>
          </div>
        </li>
      </ul>
    </div>
  </div>
</template>

<style scoped>
.m-ap-node{margin-bottom:8px;border:1px solid var(--line);border-radius:13px;background:var(--surface);overflow:hidden}
.m-ap-node.depth-0{border-color:var(--line-strong)}
.m-ap-node-head{display:grid;grid-template-columns:18px minmax(0,1fr) auto;align-items:start;column-gap:8px;width:100%;padding:12px;border:0;background:transparent;color:var(--text);text-align:left}
.m-ap-node-head:disabled{opacity:1}
.m-ap-chevron{display:grid;place-items:center;padding-top:2px;color:var(--muted)}
.m-ap-head-main{display:grid;row-gap:4px;min-width:0}
.m-ap-head-line{display:block;font-size:14px;line-height:1.35;overflow-wrap:anywhere}
.m-ap-head-line strong{margin-right:6px}
.m-ap-rel{display:inline-block;padding:1px 6px;border-radius:6px;background:var(--primary-soft);color:var(--primary);font-size:10px;font-style:normal;font-weight:700;vertical-align:middle}
.m-ap-head-sub{font-size:12px;color:var(--muted);font-variant-numeric:tabular-nums}
.m-ap-head-sub em{font-style:normal;color:var(--primary)}
.m-ap-groups{display:block;margin-top:2px}
.m-ap-group-chip{display:inline-block;margin:2px 4px 0 0;padding:1px 7px;border-radius:99px;background:var(--primary-soft);color:var(--primary);font-size:10px;font-weight:600}
.m-ap-status{display:inline-block;padding:3px 8px;border-radius:99px;background:var(--surface-2);color:var(--muted);font-size:11px;font-weight:700;white-space:nowrap}
.m-ap-status[data-status="met"],.m-ap-status[data-status="exceeded"]{background:var(--green-soft);color:var(--green)}
.m-ap-status[data-status="children_unmet"]{background:var(--amber-soft);color:var(--amber)}
.m-ap-status[data-status="unmet"]{background:var(--red-soft);color:var(--red)}
.m-ap-bar{height:3px;background:var(--line)}
.m-ap-bar i{display:block;height:100%;background:var(--primary)}
.m-ap-bar i[data-status="met"],.m-ap-bar i[data-status="exceeded"]{background:var(--green)}
.m-ap-bar i[data-status="children_unmet"]{background:var(--amber)}
.m-ap-bar i[data-status="unmet"]{background:var(--red)}
.m-ap-body{padding:8px 8px 6px 14px;border-top:1px solid var(--line);background:var(--surface-2)}
.m-ap-courses{list-style:none;margin:4px 0 2px;padding:0}
.m-ap-course{display:grid;grid-template-columns:minmax(0,1fr) auto;align-items:center;column-gap:8px;padding:9px 10px;margin-bottom:6px;border:1px solid var(--line);border-radius:10px;background:var(--surface)}
.m-ap-course[data-status="failed"]{border-color:var(--red-line);background:var(--red-soft)}
.m-ap-course-main{min-width:0}
.m-ap-course-main strong{display:block;font-size:13px;line-height:1.35;overflow-wrap:anywhere}
.m-ap-course-main p{margin:3px 0 0;font-size:11px;color:var(--muted);line-height:1.45;overflow-wrap:anywhere}
.m-ap-course-right{display:grid;justify-items:end;row-gap:3px}
.m-ap-score{font-size:12px;font-weight:700;font-variant-numeric:tabular-nums;color:var(--text)}
.m-ap-pill{display:inline-block;padding:2px 7px;border-radius:99px;background:var(--surface-2);color:var(--muted);font-size:10px;font-style:normal;font-weight:700;white-space:nowrap}
.m-ap-pill[data-status="passed"],.m-ap-pill[data-status="substituted"]{background:var(--green-soft);color:var(--green)}
.m-ap-pill[data-status="in_progress"]{background:var(--primary-soft);color:var(--primary)}
.m-ap-pill[data-status="failed"]{background:var(--red-soft);color:var(--red)}
</style>
