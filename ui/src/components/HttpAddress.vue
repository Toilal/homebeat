<script setup lang="ts">
import { computed, ref } from 'vue'

import type { Problem, Settings } from '../api/generated'
import { draftOf } from '../draft'
import { portOf, textsOf } from '../problems'
import { useSettingsStore } from '../stores/settings'

const props = defineProps<{ settings: Settings }>()

const store = useSettingsStore()
const { draft, settle } = draftOf(() => ({ port: String(props.settings.http_port) }))
const problems = ref<Problem[]>([])
const moves = computed(
  () => !props.settings.forced_port && portOf(draft.value.port) !== props.settings.http_port,
)

async function save() {
  const wrong = await store.saveHttpPort(portOf(draft.value.port))
  problems.value = wrong ?? []
  if (!wrong) await settle()
}
</script>

<template>
  <v-card border flat>
    <v-card-text>
      <h2 class="text-title-medium mb-2">Accès simple</h2>
      <p class="mb-4">
        L’adresse en <code>http</code> sert à la maison, même quand internet ou l’accès sécurisé
        manque.
      </p>
      <form @submit.prevent="save">
        <v-text-field
          v-model="draft.port"
          label="Port de l’accès simple"
          type="number"
          inputmode="numeric"
          :error-messages="textsOf(problems, 'port')"
        />
        <p v-if="settings.forced_port" class="mb-4">
          homebeat a été lancé sur le port {{ settings.forced_port }}. Le port choisi ici servira
          quand il sera lancé sans l’option <code>--port</code>.
        </p>
        <p v-else-if="moves" class="mb-4">
          L’adresse va changer : les favoris garderont l’ancienne.
        </p>
        <v-btn type="submit" color="primary" variant="tonal" :loading="store.saving">
          Enregistrer
        </v-btn>
      </form>
    </v-card-text>
  </v-card>
</template>
