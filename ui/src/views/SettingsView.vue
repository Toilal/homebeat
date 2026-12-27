<script setup lang="ts">
import { computed } from 'vue'
import { useTheme } from 'vuetify'

import SecureAccess from '../components/SecureAccess.vue'
import { useStatusStore } from '../stores/status'
import { saveTheme, type Theme, THEMES } from '../theme'

const status = useStatusStore()
const theme = useTheme()
const chosen = computed({
  get: () => (theme.isSystem.value ? 'system' : theme.name.value) as Theme,
  set(choice: Theme | null) {
    if (!choice) return
    theme.change(choice)
    saveTheme(choice)
  },
})
</script>

<template>
  <h1 class="text-headline-medium mb-4">Paramètres</h1>
  <v-card border flat>
    <v-card-text>
      <v-radio-group v-model="chosen" label="Thème" color="primary" hide-details>
        <v-radio v-for="{ value, title } in THEMES" :key="value" :value="value" :label="title" />
      </v-radio-group>
      <p class="mt-4 text-medium-emphasis">
        « Par défaut » suit le réglage du système. Ce choix ne vaut que pour ce navigateur.
      </p>
    </v-card-text>
  </v-card>
  <SecureAccess v-if="status.status" :https="status.status.https" class="mt-6" />
</template>
