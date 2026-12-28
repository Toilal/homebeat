<script setup lang="ts">
import { computed, onMounted, watch } from 'vue'
import { useTheme } from 'vuetify'

import HttpAddress from '../components/HttpAddress.vue'
import SecureAccess from '../components/SecureAccess.vue'
import { retryWhile } from '../retry'
import { useSettingsStore } from '../stores/settings'
import { useStatusStore } from '../stores/status'
import { saveTheme, type Theme, THEMES } from '../theme'

const status = useStatusStore()
const settings = useSettingsStore()
onMounted(settings.load)
watch(() => status.status, settings.load)
retryWhile(
  computed(() => settings.unreachable),
  settings.load,
)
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
  <v-alert v-if="settings.refused" type="warning" variant="tonal" class="mt-6">
    Pour changer les autres réglages, ouvrez homebeat par l’adresse IP de sa machine.
  </v-alert>
  <v-alert v-if="settings.moved" type="info" variant="tonal" class="any-wrap mt-6">
    <p v-if="settings.moved.later">
      L’accès sécurisé s’ouvrira à l’adresse {{ settings.moved.later }} une fois son certificat
      obtenu, dans quelques minutes. D’ici là, suivez-le à l’adresse
      <a :href="`${settings.moved.now}/parametres`">{{ settings.moved.now }}</a>.
    </p>
    <p v-else>
      homebeat s’ouvre maintenant à l’adresse
      <a :href="`${settings.moved.now}/parametres`">{{ settings.moved.now }}</a>.
    </p>
  </v-alert>
  <v-alert v-if="settings.error" type="error" variant="tonal" class="mt-6">
    {{ settings.error }}
  </v-alert>
  <SecureAccess
    v-if="status.status"
    :https="status.status.https"
    :settings="settings.settings"
    class="mt-6"
  />
  <HttpAddress v-if="settings.settings" :settings="settings.settings" class="mt-6" />
</template>
