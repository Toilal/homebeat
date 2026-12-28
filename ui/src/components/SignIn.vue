<script setup lang="ts">
import { ref } from 'vue'

import { signIn } from '../api/generated'
import { ApiError } from '../api/request'
import { dateTime } from '../dates'

const props = defineProps<{ entered: () => Promise<unknown> }>()

const password = ref('')
const error = ref('')
const trying = ref(false)

const reasonOf = (cause: unknown) => {
  if (!(cause instanceof ApiError)) return 'Le service ne répond pas.'
  if (cause.status === 401) return 'Ce n’est pas le bon mot de passe.'
  if (cause.status !== 429) return 'La connexion a échoué.'
  return `Trop d’essais. Un autre sera possible le ${dateTime(JSON.parse(cause.body).retry)}.`
}

async function enter() {
  if (trying.value) return
  trying.value = true
  error.value = ''
  try {
    await signIn({ password: password.value })
    password.value = ''
  } catch (cause) {
    // No password is asked any more.
    if (!(cause instanceof ApiError && cause.status === 409)) error.value = reasonOf(cause)
  }
  if (!error.value) await props.entered()
  trying.value = false
}
</script>

<template>
  <v-card border flat max-width="400" class="mx-auto mt-6">
    <v-card-text>
      <h1 class="text-title-large mb-4">Se connecter</h1>
      <form @submit.prevent="enter">
        <v-text-field
          v-model="password"
          label="Mot de passe de la maison"
          type="password"
          autocomplete="current-password"
          autofocus
          class="mb-2"
          :error-messages="error"
        />
        <v-btn type="submit" color="primary" variant="tonal" block :loading="trying">
          Se connecter
        </v-btn>
      </form>
    </v-card-text>
  </v-card>
</template>
