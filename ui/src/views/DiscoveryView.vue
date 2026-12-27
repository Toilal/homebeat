<script setup lang="ts">
import DeviceSections from '../components/DeviceSections.vue'
import { useDevicesStore } from '../stores/devices'
import { useStatusStore } from '../stores/status'

const store = useDevicesStore()
const status = useStatusStore()
</script>

<template>
  <h1>Découverte</h1>
  <p v-if="status.status?.discovery === 'failed'" role="alert">
    La recherche des appareils n’a pas pu démarrer : homebeat n’a pas accès au réseau.
  </p>
  <DeviceSections v-if="store.discovered.length > 0" v-slot="{ device }" :devices="store.discovered">
    <button type="button" :aria-label="`Ajouter ${device.name}`" @click="store.add(device)">
      Ajouter
    </button>
  </DeviceSections>
  <p v-else-if="!store.loaded || status.status?.discovery === 'searching'">
    Recherche des appareils…
  </p>
  <p v-else-if="status.status?.discovery === 'running'">Aucun nouvel appareil trouvé.</p>
</template>
