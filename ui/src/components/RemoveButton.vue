<script setup lang="ts">
defineProps<{ name: string }>()
const emit = defineEmits<{ remove: [] }>()
</script>

<template>
  <v-dialog max-width="400" :aria-label="`Retirer ${name} ?`">
    <template #activator="{ props: opening }">
      <v-btn v-bind="opening" variant="text" :aria-label="`Retirer ${name}`">Retirer</v-btn>
    </template>
    <template #default="{ isActive }">
      <v-card>
        <v-card-title class="title">Retirer {{ name }} ?</v-card-title>
        <v-card-actions>
          <v-btn @click="isActive.value = false">Annuler</v-btn>
          <v-btn
            color="error"
            @click="
              () => {
                isActive.value = false
                emit('remove')
              }
            "
          >
            Confirmer
          </v-btn>
        </v-card-actions>
      </v-card>
    </template>
  </v-dialog>
</template>

<style scoped>
.title {
  white-space: normal;
  overflow-wrap: anywhere;
}
</style>
