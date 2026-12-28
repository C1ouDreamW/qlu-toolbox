<script setup lang="ts">
import { X } from 'lucide-vue-next'

defineProps<{ title: string; open: boolean }>()
const emit = defineEmits<{ close: [] }>()
</script>

<template>
  <Transition name="picker-fade">
    <button v-if="open" type="button" class="picker-scrim" aria-label="关闭" @click="emit('close')" />
  </Transition>
  <Transition name="picker-sheet">
    <section v-if="open" class="picker-sheet" role="dialog" aria-modal="true" :aria-label="title">
      <div class="sheet-handle" />
      <header>
        <h2>{{ title }}</h2>
        <button type="button" aria-label="关闭" @click="emit('close')"><X /></button>
      </header>
      <div class="picker-sheet-body"><slot /></div>
      <footer v-if="$slots.footer"><slot name="footer" /></footer>
    </section>
  </Transition>
</template>

<style scoped>
.picker-scrim{position:fixed;z-index:40;top:0;right:0;bottom:0;left:0;border:0;background:var(--scrim);-webkit-backdrop-filter:blur(4px);backdrop-filter:blur(4px)}
.picker-sheet{position:fixed;z-index:41;right:0;bottom:0;left:0;max-width:680px;margin:auto;padding:8px 18px calc(16px + var(--safe-area-inset-bottom));border-radius:24px 24px 0 0;color:var(--text);background:var(--surface);box-shadow:var(--shadow-sheet)}
.sheet-handle{width:40px;height:4px;margin:0 auto 10px;border-radius:9px;background:var(--sheet-handle)}
.picker-sheet header{display:flex;align-items:center;justify-content:space-between;padding:2px 0 4px}
.picker-sheet h2{margin:0;color:var(--text);font-size:19px}
.picker-sheet header button{display:grid;place-items:center;width:38px;height:38px;margin-right:-8px;border:0;border-radius:12px;color:var(--muted);background:transparent}
.picker-sheet header button svg{width:19px}
.picker-sheet footer{margin-top:14px}
.picker-sheet footer :deep(.primary){margin-top:0}
.picker-fade-enter-active,.picker-fade-leave-active,.picker-sheet-enter-active,.picker-sheet-leave-active{transition:.2s ease}
.picker-sheet-enter-from,.picker-sheet-leave-to{transform:translateY(100%)}
.picker-fade-enter-from,.picker-fade-leave-to{opacity:0}
@media(prefers-reduced-motion:reduce){.picker-fade-enter-active,.picker-fade-leave-active,.picker-sheet-enter-active,.picker-sheet-leave-active{transition:none}}
</style>
