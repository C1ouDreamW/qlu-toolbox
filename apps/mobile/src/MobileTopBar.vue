<script setup lang="ts">
import { ArrowLeft } from 'lucide-vue-next'

withDefaults(defineProps<{
  title: string
  backLabel?: string
  backDisabled?: boolean
}>(), {
  backLabel: '返回',
  backDisabled: false,
})

const emit = defineEmits<{ back: [] }>()
</script>

<template>
  <header class="mobile-topbar">
    <button
      type="button"
      class="mobile-topbar-back"
      :aria-label="backLabel"
      :disabled="backDisabled"
      @click="emit('back')"
    >
      <ArrowLeft />
    </button>
    <h1 class="mobile-topbar-title">{{ title }}</h1>
    <div class="mobile-topbar-right"><slot name="right" /></div>
  </header>
</template>

<style scoped>
.mobile-topbar {
  position: sticky;
  top: 0;
  z-index: 10;
  display: grid;
  grid-template-columns: 52px minmax(0, 1fr) 52px;
  align-items: center;
  min-height: calc(56px + var(--safe-area-inset-top));
  padding: calc(8px + var(--safe-area-inset-top)) 12px 8px;
  border-bottom: 1px solid var(--line);
  background: var(--topbar-glass);
  -webkit-backdrop-filter: blur(14px);
  backdrop-filter: blur(14px);
}

.mobile-topbar-back {
  display: grid;
  place-items: center;
  width: 40px;
  height: 40px;
  padding: 0;
  border: 0;
  border-radius: 12px;
  color: var(--text);
  background: transparent;
  -webkit-tap-highlight-color: transparent;
}

.mobile-topbar-back:active:not(:disabled) {
  background: var(--surface-3);
}

.mobile-topbar-back:disabled {
  opacity: .42;
}

.mobile-topbar-back svg {
  width: 21px;
  height: 21px;
}

.mobile-topbar-title {
  margin: 0;
  overflow: hidden;
  color: var(--text);
  font-size: 17px;
  font-weight: 700;
  line-height: 1.3;
  letter-spacing: -.01em;
  text-align: center;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.mobile-topbar-right {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  min-width: 40px;
}
</style>
