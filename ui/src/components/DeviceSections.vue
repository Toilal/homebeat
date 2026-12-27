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
      <v-list tag="ul" role="list" lines="two" class="ma-0">
        <v-list-item
          v-for="device in section.devices"
          :key="device.id"
          tag="li"
          role="listitem"
          :class="{ unseen: !device.seen }"
        >
          <template #prepend>
            <v-avatar :color="device.seen ? 'primary' : undefined" variant="tonal">
              <v-icon :icon="ICONS[device.kind]" />
            </v-avatar>
          </template>
          <v-list-item-title class="name">{{ device.name }}</v-list-item-title>
          <v-list-item-subtitle>
            {{ [device.model, device.address].filter(Boolean).join(' · ') }}
          </v-list-item-subtitle>
          <v-list-item-subtitle v-if="!device.seen">
            Vu pour la dernière fois le {{ lastSeen(device) }}
          </v-list-item-subtitle>
          <template #append>
            <div class="ms-2"><slot :device="device" /></div>
          </template>
        </v-list-item>
      </v-list>
    </v-card>
  </section>
</template>

<style scoped>
.name {
  white-space: normal;
  overflow-wrap: anywhere;
}

.unseen :is(.name, .v-avatar) {
  opacity: 0.6;
}
</style>
