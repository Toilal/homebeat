<script setup lang="ts">
import { onMounted } from 'vue'

import { useStatusStore } from './stores/status'

const store = useStatusStore()
onMounted(store.load)
</script>

<template>
  <header>
    <RouterLink to="/">homebeat</RouterLink>
  </header>
  <main>
    <RouterView />
  </main>
  <footer>
    <span v-if="store.unreachable" role="alert">Le service ne répond pas.</span>
    <span v-else-if="store.status">Version {{ store.status.version }}</span>
  </footer>
</template>
