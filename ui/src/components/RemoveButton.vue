<script setup lang="ts">
import { ref } from 'vue'

defineProps<{ name: string }>()
const emit = defineEmits<{ remove: [] }>()

const asking = ref(false)
</script>

<template>
  <span v-if="asking" role="group" :aria-label="`Retirer ${name} ?`">
    <button type="button" @click="emit('remove')">Confirmer</button>
    <button type="button" @click="asking = false">Annuler</button>
  </span>
  <button v-else type="button" :aria-label="`Retirer ${name}`" @click="asking = true">
    Retirer
  </button>
</template>
