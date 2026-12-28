<script setup lang="ts">
import { computed, ref } from 'vue'

import type { Problem, Settings } from '../api/generated'
import { draftOf } from '../draft'
import { textsOf } from '../problems'
import { useSettingsStore } from '../stores/settings'
import QrCode from './QrCode.vue'

const props = defineProps<{ settings: Settings }>()

const store = useSettingsStore()
const { draft, settle } = draftOf(() => ({ url: props.settings.public_url ?? '' }))
const password = ref('')
const problems = ref<Problem[]>([])
const overHttp = computed(() => location.protocol === 'http:')

async function save() {
  const wrong = await store.savePublicUrl({
    url: draft.value.url,
    password: password.value || null,
  })
  problems.value = wrong ?? []
  if (wrong) return
  password.value = ''
  await settle()
}

async function forget() {
  problems.value = []
  if (!(await store.forgetPublicUrl())) await settle()
}
</script>

<template>
  <v-card border flat>
    <v-card-text class="any-wrap">
      <h2 class="text-title-medium mb-2">Adresse externe</h2>
      <template v-if="settings.public_url">
        <p>
          <a :href="settings.public_url" class="text-primary">{{ settings.public_url }}</a>
        </p>
        <QrCode
          :text="settings.public_url"
          label="QR code de l’adresse externe"
          class="qr d-block my-2"
        />
        <p class="mb-4">Scannez ce code avec un téléphone pour y ouvrir homebeat.</p>
      </template>
      <p v-else class="mb-4">
        Si vous ouvrez homebeat par une adresse que vous gérez vous-même, avec un proxy par exemple,
        donnez-la : le QR code y mènera, et le mot de passe y sera demandé.
      </p>
      <form @submit.prevent="save">
        <v-text-field
          v-model="draft.url"
          label="Adresse externe"
          placeholder="https://homebeat.example.org"
          hint="En https. Le proxy doit transmettre à homebeat le nom demandé (l’en-tête Host) : sans cela, le mot de passe pourrait ne pas être demandé."
          persistent-hint
          class="mb-4"
          inputmode="url"
          autocapitalize="off"
          autocomplete="off"
          spellcheck="false"
          :error-messages="textsOf(problems, 'public_url')"
        />
        <v-text-field
          v-if="!settings.has_password"
          v-model="password"
          label="Mot de passe de la maison"
          type="password"
          autocomplete="new-password"
          :hint="
            'Au moins 12 caractères.' +
            (overHttp ? ' Il passera en clair sur le réseau de la maison.' : '')
          "
          persistent-hint
          class="mb-4"
          :error-messages="textsOf(problems, 'password')"
        />
        <div class="d-flex flex-wrap ga-2">
          <v-btn type="submit" color="primary" variant="tonal" :loading="store.saving">
            Enregistrer
          </v-btn>
          <v-btn v-if="settings.public_url" variant="text" @click="forget">Retirer</v-btn>
        </div>
      </form>
    </v-card-text>
  </v-card>
</template>

<style scoped>
.qr {
  width: 200px;
  max-width: 100%;
}
</style>
