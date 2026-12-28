<script setup lang="ts">
import { computed, ref } from 'vue'

import type { Dns, Problem, Settings } from '../api/generated'
import { draftOf } from '../draft'
import { portOf, textsOf } from '../problems'
import { useSettingsStore } from '../stores/settings'

const props = defineProps<{ settings: Settings }>()

const store = useSettingsStore()
const saved = computed(() => props.settings.secure)
const { draft, settle } = draftOf(() => ({
  dns: saved.value?.dns ?? ('desec' as Dns),
  name: saved.value?.name ?? '',
  zone: saved.value?.zone ?? '',
  port: String(saved.value?.port ?? 8443),
  staging: saved.value?.staging ?? false,
}))
const token = ref('')
const problems = ref<Problem[]>([])

const keepsToken = computed(() => saved.value?.has_token && saved.value.dns === draft.value.dns)
const renamed = computed(() => draft.value.name.trim().toLowerCase() !== saved.value?.name)
const moves = computed(
  () => saved.value?.on && (renamed.value || portOf(draft.value.port) !== saved.value.port),
)
const replaced = computed(
  () => saved.value?.on && (renamed.value || draft.value.staging !== saved.value.staging),
)
const overHttp = location.protocol === 'http:'

async function save() {
  const { dns, name, zone, port, staging } = draft.value
  const wrong = await store.saveSecure({
    dns,
    name,
    zone: dns === 'desec' && zone ? zone : null,
    token: (!props.settings.token_address && token.value) || null,
    port: portOf(port),
    staging,
  })
  problems.value = wrong ?? []
  if (wrong) return
  token.value = ''
  await settle()
}

async function act(action: () => Promise<unknown>) {
  problems.value = []
  await action()
}
</script>

<template>
  <form @submit.prevent="save">
    <v-radio-group
      :model-value="draft.dns"
      label="Service qui porte le nom"
      color="primary"
      inline
      @update:model-value="(dns) => dns && (draft.dns = dns)"
    >
      <v-radio value="desec" label="deSEC" />
      <v-radio value="duckdns" label="DuckDNS" />
    </v-radio-group>
    <v-text-field
      v-model="draft.name"
      label="Nom de homebeat"
      hint="L’adresse à ouvrir, au complet."
      persistent-hint
      class="mb-4"
      :placeholder="draft.dns === 'desec' ? 'homebeat.maison.example.org' : 'NOM.duckdns.org'"
      autocapitalize="off"
      autocomplete="off"
      spellcheck="false"
      :error-messages="textsOf(problems, 'name')"
    />
    <v-text-field
      v-if="draft.dns === 'desec'"
      v-model="draft.zone"
      label="Domaine créé chez deSEC"
      placeholder="maison.example.org"
      hint="Tel qu’il est dans votre liste de domaines chez deSEC : c’est la fin du nom. Laissez vide si c’est le nom entier."
      persistent-hint
      class="mb-4"
      autocapitalize="off"
      autocomplete="off"
      spellcheck="false"
      :error-messages="textsOf(problems, 'zone')"
    />
    <div v-if="settings.token_address" class="mb-4">
      <p v-for="text in textsOf(problems, 'token')" :key="text" class="text-error" role="alert">
        {{ text }}
      </p>
      {{ keepsToken ? 'Le jeton est enregistré. Il' : 'Le jeton' }} ne se change que depuis
      <a :href="`${settings.token_address}/parametres`" class="text-primary">l’adresse sécurisée</a>.
    </div>
    <v-text-field
      v-else
      v-model="token"
      label="Jeton"
      type="password"
      autocomplete="off"
      :hint="
        keepsToken
          ? 'Enregistré : laissez vide pour le garder.'
          : overHttp
            ? 'Il passera en clair sur le réseau de la maison, faute d’adresse sécurisée.'
            : ''
      "
      persistent-hint
      class="mb-4"
      :error-messages="textsOf(problems, 'token')"
    />
    <v-text-field
      v-model="draft.port"
      label="Port de l’accès sécurisé"
      type="number"
      inputmode="numeric"
      :error-messages="textsOf(problems, 'port')"
    />
    <v-checkbox
      :model-value="draft.staging"
      label="Certificats de test, que les navigateurs refusent"
      color="primary"
      @update:model-value="(staging) => (draft.staging = !!staging)"
    />
    <v-alert v-if="moves || replaced" type="warning" variant="tonal" class="mb-4">
      <p v-if="moves">
        L’adresse va changer : les applications installées, les favoris et les codes scannés
        garderont l’ancienne.
      </p>
      <p v-if="replaced">
        Un autre certificat remplacera l’actuel.
        {{
          draft.staging
            ? 'Les applications installées ne s’ouvriront plus avec un certificat de test.'
            : 'Il n’en est donné que cinq par semaine pour un même nom.'
        }}
      </p>
    </v-alert>
    <div class="d-flex flex-wrap ga-2">
      <v-btn type="submit" color="primary" variant="tonal" :loading="store.saving">
        {{ saved?.on ? 'Enregistrer' : 'Activer' }}
      </v-btn>
      <v-btn v-if="saved?.on" variant="text" @click="act(store.turnOff)">Désactiver</v-btn>
      <v-btn v-else-if="saved?.has_token" variant="text" @click="act(store.forget)">
        Oublier le jeton
      </v-btn>
    </div>
  </form>
</template>
