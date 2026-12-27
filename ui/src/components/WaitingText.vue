<script setup lang="ts">
import { useStatusStore } from '../stores/status'

defineProps<{ text: string }>()

const status = useStatusStore()
</script>

<template>
  <div v-if="!status.unreachable">
    <p class="mb-2">{{ text }}…</p>
    <v-progress-linear indeterminate color="primary" rounded :aria-label="text" />
  </div>
</template>
