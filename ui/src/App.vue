<script setup lang="ts">
import { onMounted, onUnmounted } from 'vue'

import { follow } from './follow'
import { useDevicesStore } from './stores/devices'
import { useStatusStore } from './stores/status'

const status = useStatusStore()
const devices = useDevicesStore()

let stop = () => {}
onMounted(() => {
  stop = follow(() => {
    status.load()
    devices.load()
  })
})
onUnmounted(() => stop())
</script>

<template>
  <header>
    <RouterLink to="/">homebeat</RouterLink>
    <nav>
      <RouterLink to="/">Maison</RouterLink>
      <RouterLink to="/decouverte">Découverte</RouterLink>
    </nav>
  </header>
  <main>
    <p v-if="devices.error" role="alert">{{ devices.error }}</p>
    <RouterView />
  </main>
  <footer>
    <span v-if="status.unreachable" role="alert">Le service ne répond pas.</span>
    <span v-else-if="status.status">Version {{ status.status.version }}</span>
  </footer>
</template>
