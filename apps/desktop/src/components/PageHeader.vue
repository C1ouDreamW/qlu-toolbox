<script setup lang="ts">
defineProps<{ title: string; description?: string }>()
</script>
<template><header class="page-header"><div class="page-header-copy"><h1>{{ title }}</h1><p v-if="description">{{ description }}</p></div><slot /></header></template>
