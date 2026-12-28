<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useTheme } from 'vuetify'

import { signOut } from '../api/generated'
import HttpAddress from '../components/HttpAddress.vue'
import PublicAddress from '../components/PublicAddress.vue'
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
const CONDITIONS = {
  certificate: 'une fois son certificat obtenu, dans quelques minutes',
  rule: 'une fois que la règle de la box y mène, et jusqu’à une heure après si le nom doit suivre',
  name: 'd’ici une heure, le temps que le nom suive',
}

const signingOutFailed = ref(false)
async function leave() {
  signingOutFailed.value = false
  try {
    await signOut()
  } catch {
    signingOutFailed.value = true
  }
  await status.load()
}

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
      L’accès sécurisé s’ouvrira à l’adresse {{ settings.moved.later }}
      {{ CONDITIONS[settings.moved.once ?? 'certificate'] }}. D’ici là, ouvrez homebeat, de la
      maison, à l’adresse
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
    :rule="status.status.rule"
    :settings="settings.settings"
    class="mt-6"
  />
  <PublicAddress v-if="settings.settings" :settings="settings.settings" class="mt-6" />
  <HttpAddress v-if="settings.settings" :settings="settings.settings" class="mt-6" />
  <v-card v-if="status.status?.signed_in" border flat class="mt-6">
    <v-card-text>
      <h2 class="text-title-medium mb-2">Cet appareil</h2>
      <p class="mb-4">Il est connecté, et le reste tant qu’il sert au moins tous les 90 jours.</p>
      <v-alert v-if="signingOutFailed" type="error" variant="tonal" class="mb-4">
        Il n’a pas pu être déconnecté.
      </v-alert>
      <v-btn variant="tonal" @click="leave">Se déconnecter</v-btn>
    </v-card-text>
  </v-card>
</template>
