<script setup lang="ts">
import { computed } from 'vue'

import type { Device } from '../api/generated'
import { ICONS, lastSeen, sections } from '../devices'

const props = defineProps<{ devices: Device[] }>()
defineSlots<{ default(slot: { device: Device }): unknown }>()

const shown = computed(() => sections(props.devices))
</script>

<template>
  <section v-for="section in shown" :key="section.category" class="mb-6">
    <h2 class="text-title-medium mb-2">{{ section.title }}</h2>
    <v-card border flat>
      <ul>
        <li
          v-for="device in section.devices"
          :key="device.id"
          class="d-flex align-center ga-4 px-4 py-3"
          :class="{ unseen: !device.seen }"
        >
          <v-avatar :color="device.seen ? 'primary' : undefined" variant="tonal">
            <v-icon :icon="ICONS[device.kind]" />
          </v-avatar>
          <div class="any-wrap flex-grow-1">
            <div class="name">{{ device.name }}</div>
            <div class="text-body-medium text-medium-emphasis">
              {{ [device.model, device.address].filter(Boolean).join(' · ') }}
            </div>
            <div v-if="!device.seen" class="text-body-medium text-medium-emphasis">
              Vu pour la dernière fois le {{ lastSeen(device) }}
            </div>
          </div>
          <slot :device="device" />
        </li>
      </ul>
    </v-card>
  </section>
</template>

<style scoped>
ul {
  margin: 0;
  padding: 8px 0;
  list-style: none;
}

.unseen :is(.name, .v-avatar) {
  opacity: 0.6;
}
</style>
