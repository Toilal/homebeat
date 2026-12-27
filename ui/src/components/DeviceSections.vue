<script setup lang="ts">
import { computed } from 'vue'

import type { Device } from '../api/generated'
import { lastSeen, sections } from '../devices'

const props = defineProps<{ devices: Device[] }>()
defineSlots<{ default(slot: { device: Device }): unknown }>()

const shown = computed(() => sections(props.devices))
</script>

<template>
  <section v-for="section in shown" :key="section.category">
    <h2>{{ section.title }}</h2>
    <ul>
      <li v-for="device in section.devices" :key="device.id" :class="{ unseen: !device.seen }">
        <div>
          <strong>{{ device.name }}</strong>
          <small>{{ [device.model, device.address].filter(Boolean).join(' · ') }}</small>
          <small v-if="!device.seen">Vu pour la dernière fois le {{ lastSeen(device) }}</small>
        </div>
        <slot :device="device" />
      </li>
    </ul>
  </section>
</template>
