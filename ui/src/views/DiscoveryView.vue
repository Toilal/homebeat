<script setup lang="ts">
import DeviceSections from '../components/DeviceSections.vue'
import { useDevicesStore } from '../stores/devices'
import { useStatusStore } from '../stores/status'

const store = useDevicesStore()
const status = useStatusStore()
</script>

<template>
  <h1 class="text-headline-medium mb-4">Découverte</h1>
  <v-alert v-if="status.status?.discovery === 'failed'" type="error" variant="tonal" class="mb-4">
    La recherche des appareils n’a pas pu démarrer : homebeat n’a pas accès au réseau.
  </v-alert>
  <DeviceSections v-if="store.discovered.length > 0" v-slot="{ device }" :devices="store.discovered">
    <v-btn
      variant="tonal"
      color="primary"
      :aria-label="`Ajouter ${device.name}`"
      @click="store.add(device)"
    >
      Ajouter
    </v-btn>
  </DeviceSections>
  <div v-else-if="!store.loaded || status.status?.discovery === 'searching'">
    <p class="mb-2">Recherche des appareils…</p>
    <v-progress-linear indeterminate color="primary" rounded aria-label="Recherche" />
  </div>
  <p v-else-if="status.status?.discovery === 'running'">Aucun nouvel appareil trouvé.</p>
</template>
