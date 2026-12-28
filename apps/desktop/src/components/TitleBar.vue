<script setup lang="ts">
import { Minus, Square, X } from 'lucide-vue-next'
import { logoUrl } from '@/assets'
const api = window.lumatile
const isMac = api.platform === 'darwin'
function drag(event: MouseEvent) {
  if (event.button === 0 && event.detail === 1) api.windowAction('drag')
}
</script>

<template>
  <header class="titlebar" :class="{ 'is-macos': isMac }">
    <div class="titlebar-drag" @mousedown="drag" @dblclick="api.windowAction('maximize')"><span class="app-dot"><img :src="logoUrl" alt="" /></span><span>一格有光 · LumaTile</span></div>
    <div v-if="!isMac" class="window-controls">
      <button aria-label="最小化" @click="api.windowAction('minimize')"><Minus :size="15" /></button>
      <button aria-label="最大化" @click="api.windowAction('maximize')"><Square :size="13" /></button>
      <button class="window-close" aria-label="关闭" @click="api.windowAction('close')"><X :size="16" /></button>
    </div>
  </header>
</template>
