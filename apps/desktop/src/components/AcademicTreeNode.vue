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
  <div class="ap-node" :class="`depth-${Math.min(node.depth, 4)}`" :data-status="node.status">
    <button
      type="button"
      class="ap-node-head"
      :disabled="!hasBody"
      :aria-expanded="hasBody ? isExpanded : undefined"
      @click="hasBody && emit('toggle', node.id)"
    >
      <span class="ap-node-chevron" aria-hidden="true">
        <ChevronDown v-if="hasBody && isExpanded" :size="15" />
        <ChevronRight v-else-if="hasBody" :size="15" />
      </span>
      <div class="ap-node-title">
        <strong>{{ node.label }}</strong>
        <span v-if="node.relationLabel" class="ap-rel-badge">{{ node.relationLabel }}</span>
        <span v-for="group in node.courseGroups" :key="group" class="ap-group-chip">{{ group }}</span>
      </div>
      <div class="ap-node-meta">
        <span class="ap-credits">
          已修 <b>{{ formatCredit(node.earnedCredits) }}</b> / {{ formatCredit(node.requiredCredits) }}
          <em v-if="node.inProgressCredits > 0" class="ap-ip-text"> · 在修 {{ formatCredit(node.inProgressCredits) }}</em>
        </span>
        <span class="ap-status-badge" :data-status="node.status">{{ node.statusLabel }}</span>
      </div>
    </button>

    <div v-if="node.requiredCredits > 0" class="ap-node-bar">
      <i :data-status="node.status" :style="{ width: `${nodePercent}%` }" />
    </div>

    <div v-if="hasBody && isExpanded" class="ap-node-body">
      <AcademicTreeNode
        v-for="child in node.children"
        :key="child.id"
        :node="child"
        :expanded-ids="expandedIds"
        :force-expand="forceExpand"
        @toggle="emit('toggle', $event)"
      />

      <ul v-if="node.courses.length" class="ap-course-list">
        <li
          v-for="(course, idx) in node.courses"
          :key="`${node.id}-${course.code}-${course.termLabel}-${idx}`"
          class="ap-course-row"
          :data-status="course.status"
        >
          <div class="ap-course-main">
            <strong>{{ course.name }}</strong>
            <div class="ap-course-sub">
              <span v-if="course.code">{{ course.code }}</span>
              <span>{{ formatCredit(course.credit) }} 学分</span>
              <span v-if="course.groupName" class="ap-course-group">{{ course.groupName }}</span>
              <span v-if="course.termLabel">{{ course.termLabel }}</span>
              <span v-else-if="course.suggestedTermLabel">建议 {{ course.suggestedTermLabel }}</span>
              <span v-if="course.nature">{{ course.nature }}</span>
            </div>
          </div>
          <div class="ap-course-right">
            <span v-if="course.score || course.maxScore" class="ap-course-score">
              {{ course.maxScore === '未开放' ? '未开放' : (course.maxScore || course.score) }}
              <small v-if="course.makeupScore">补 {{ course.makeupScore }}</small>
              <small v-if="course.retakeScore">重 {{ course.retakeScore }}</small>
            </span>
            <span class="ap-course-pill" :data-status="course.status">{{ course.statusLabel }}</span>
          </div>
        </li>
      </ul>
    </div>
  </div>
</template>
