<script setup lang="ts">
import { mdiHomeVariant } from '@mdi/js'

import DeviceSections from '../components/DeviceSections.vue'
import RemoveButton from '../components/RemoveButton.vue'
import { useDevicesStore } from '../stores/devices'

const store = useDevicesStore()
</script>

<template>
  <h1 class="text-headline-medium mb-4">Maison</h1>
  <div v-if="!store.loaded">
    <p class="mb-2">Chargement…</p>
    <v-progress-linear indeterminate color="primary" rounded aria-label="Chargement" />
  </div>
  <v-empty-state
    v-else-if="store.added.length === 0"
    :icon="mdiHomeVariant"
    title="Aucun appareil pour l’instant."
  >
    <template #actions>
      <v-btn to="/decouverte" color="primary">Découvrir les appareils</v-btn>
    </template>
  </v-empty-state>
  <DeviceSections v-else v-slot="{ device }" :devices="store.added">
    <RemoveButton :name="device.name" @remove="store.remove(device)" />
  </DeviceSections>
</template>
