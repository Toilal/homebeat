<script setup lang="ts">
import DeviceSections from '../components/DeviceSections.vue'
import RemoveButton from '../components/RemoveButton.vue'
import { useDevicesStore } from '../stores/devices'

const store = useDevicesStore()
</script>

<template>
  <h1>Maison</h1>
  <p v-if="!store.loaded">Chargement…</p>
  <p v-else-if="store.added.length === 0">
    Aucun appareil pour l’instant.
    <RouterLink to="/decouverte">Découvrir les appareils</RouterLink>
  </p>
  <DeviceSections v-else v-slot="{ device }" :devices="store.added">
    <RemoveButton :name="device.name" @remove="store.remove(device)" />
  </DeviceSections>
</template>
