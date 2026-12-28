<script setup lang="ts">
import { computed, ref, watch } from 'vue'

import type { Dns, Problem, Reach, Settings } from '../api/generated'
import { domainFor, domainsOfAccount } from '../domains'
import { draftOf } from '../draft'
import { portCheckOf } from '../portCheck'
import { portOf, textsOf } from '../problems'
import { useSettingsStore } from '../stores/settings'
import { useStatusStore } from '../stores/status'

const props = defineProps<{ settings: Settings }>()
const emit = defineEmits<{ saved: [] }>()

const store = useSettingsStore()
const saved = computed(() => props.settings.secure)
const DUCKDNS = '.duckdns.org'
const isDuckdns = computed(() => draft.value.dns === 'duckdns')
const withoutDuckdns = (name: string) => name.trim().toLowerCase().replace(DUCKDNS, '')
const { draft, edited, settle } = draftOf(() => ({
  dns: saved.value?.dns ?? ('desec' as Dns),
  name: saved.value?.dns === 'duckdns' ? '' : (saved.value?.name ?? ''),
  alias: saved.value?.dns === 'duckdns' ? withoutDuckdns(saved.value.name) : '',
  zone: saved.value?.zone ?? '',
  port: String(saved.value?.port ?? 8443),
  staging: saved.value?.staging ?? false,
  reach: saved.value?.reach ?? ('home' as Reach),
  publicPort: String(saved.value?.public_port ?? ''),
}))
const token = ref('')
const password = ref('')
const problems = ref<Problem[]>([])
defineExpose({ edited: computed(() => edited.value || !!token.value || !!password.value) })

const keepsToken = computed(() => saved.value?.has_token && saved.value.dns === draft.value.dns)
const name = computed(() => {
  const { alias, name } = draft.value
  if (isDuckdns.value) return alias && alias + DUCKDNS
  return name.trim().toLowerCase()
})
const renamed = computed(() => name.value !== saved.value?.name)
const onInternet = computed(() => draft.value.reach === 'internet')
const openedPort = computed(() =>
  portOf((onInternet.value && draft.value.publicPort) || draft.value.port),
)
const savedPort = computed(
  () => (saved.value?.reach === 'internet' && saved.value.public_port) || saved.value?.port,
)
const moves = computed(
  () => saved.value?.on && (renamed.value || openedPort.value !== savedPort.value),
)
const reachChanges = computed(() => saved.value?.on && draft.value.reach !== saved.value.reach)
const ruleChanges = computed(
  () =>
    saved.value?.on &&
    onInternet.value &&
    saved.value.reach === 'internet' &&
    (openedPort.value !== savedPort.value || portOf(draft.value.port) !== saved.value.port),
)
const replaced = computed(
  () => saved.value?.on && (renamed.value || draft.value.staging !== saved.value.staging),
)
/** homebeat keeps the rule of the box by itself. */
const status = useStatusStore()
const keepsRule = computed(() => status.status?.rule?.state === 'set')

const { found, state, lookUp, cancel } = domainsOfAccount()
const ZONE_HINTS = {
  typed:
    'Tel qu’il est dans votre liste de domaines chez deSEC : c’est la fin du nom. Laissez vide si c’est le nom entier.',
  looking: 'Recherche de vos domaines chez deSEC…',
  several: 'Choisissez l’un de vos domaines : c’est la fin du nom.',
  none: 'Ce jeton ne donne aucun domaine : créez-en un chez deSEC, puis donnez-le ici.',
  unavailable: 'deSEC ne répond pas : tapez votre domaine, tel qu’il est dans votre liste chez deSEC.',
}
const zoneHint = computed(() => {
  if (state.value === 'found' && !found.value.length) return 'none'
  if (state.value === 'found' && found.value.length > 1 && !draft.value.zone) return 'several'
  return state.value === 'idle' || state.value === 'found' ? 'typed' : state.value
})
/** What homebeat last filled in by itself. */
let given = { zone: '', name: '' }
let lookedUp = ''
let isPasted = false

function forgetTokenProblems() {
  problems.value = problems.value.filter(({ field }) => field !== 'token')
}

/** Empty, or filled in by homebeat and not saved since: another can take its place. */
function isFree(field: 'zone' | 'name') {
  const typed = draft.value[field]
  return !typed || (typed === given[field] && typed !== saved.value?.[field])
}

function pickZone(zone: string) {
  draft.value.zone = zone
  if (found.value.includes(zone) && isFree('name'))
    draft.value.name = given.name = `homebeat.${zone}`
}

function takeBackGiven() {
  if (isFree('zone')) draft.value.zone = ''
  if (isFree('name')) draft.value.name = ''
  given = { zone: '', name: '' }
}

async function lookUpWith(typed: string | null) {
  lookedUp = typed ?? ''
  forgetTokenProblems()
  problems.value.push(...(await lookUp(typed)))
  if (state.value === 'unavailable') lookedUp = ''
  if (state.value !== 'found') return
  if (!isFree('zone')) return
  takeBackGiven()
  const zone = domainFor(draft.value.name, found.value)
  if (!zone) return
  pickZone(zone)
  given.zone = zone
}

function lookUpTyped() {
  const typed = token.value.trim()
  if (draft.value.dns === 'desec' && typed && typed !== lookedUp) return lookUpWith(typed)
}

watch(
  () => draft.value.dns,
  () => {
    cancel()
    lookedUp = ''
    forgetTokenProblems()
    takeBackGiven()
    return lookUpTyped()
  },
)

function typeToken() {
  if (isPasted) lookUpTyped()
  isPasted = false
}

function lookUpOnFocus() {
  if (token.value) return lookUpTyped()
  const isDone = state.value === 'looking' || state.value === 'found'
  if (keepsToken.value && !isDone) return lookUpWith(null)
}

const { check, checking } = portCheckOf(() => {
  const port = portOf(draft.value.port)
  return saved.value?.on && port === saved.value.port ? undefined : port || undefined
})
watch(
  () => draft.value.port,
  () => (problems.value = problems.value.filter(({ field }) => field !== 'port')),
)
const portErrors = computed(() => {
  const reason = check.value?.problem
  return textsOf(reason ? [{ field: 'port', reason }] : problems.value, 'port')
})
const portHint = computed(() => {
  if (checking.value) return 'Vérification du port…'
  return check.value ? 'Ce port est libre sur la machine.' : ''
})

const overHttp = location.protocol === 'http:'

async function save() {
  const wasLooking = state.value === 'looking'
  cancel()
  const { dns, zone, port, staging, reach, publicPort } = draft.value
  const wrong = await store.saveSecure({
    dns,
    name: name.value,
    zone: dns === 'desec' && zone ? zone : null,
    token: (!props.settings.token_address && token.value) || null,
    port: portOf(port),
    staging,
    reach,
    public_port: onInternet.value && publicPort ? portOf(publicPort) : null,
    password: (onInternet.value && password.value) || null,
  })
  problems.value = wrong ?? []
  if (wasLooking) lookedUp = ''
  if (wrong) return lookUpTyped()
  token.value = password.value = ''
  await settle()
  if (!store.error) emit('saved')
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
    <div v-if="settings.token_address" class="mb-4">
      <p v-for="text in textsOf(problems, 'token')" :key="text" class="text-error" role="alert">
        {{ text }}
      </p>
      {{ keepsToken ? 'Le jeton est enregistré. Il' : 'Le jeton' }} ne se change que depuis
      <a :href="`${settings.token_address}/parametres`" class="text-primary">l’adresse sécurisée</a>.
      <template v-if="saved?.reach === 'internet'">
        Si elle ne s’ouvre pas de la maison, désactivez l’accès sécurisé : il se changera ici.
      </template>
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
      @paste="isPasted = true"
      @update:model-value="typeToken"
      @change="lookUpTyped"
    />
    <v-combobox
      v-if="draft.dns === 'desec'"
      :model-value="draft.zone"
      :items="found"
      :menu-icon="found.length ? undefined : ''"
      :menu-props="{ contentClass: 'whole-titles' }"
      :loading="state === 'looking'"
      label="Domaine créé chez deSEC"
      placeholder="maison.example.org"
      :hint="ZONE_HINTS[zoneHint]"
      persistent-hint
      class="mb-4"
      autocapitalize="off"
      autocomplete="off"
      spellcheck="false"
      :error-messages="textsOf(problems, 'zone')"
      @update:model-value="(zone) => pickZone(zone ?? '')"
      @update:focused="(focused) => focused && lookUpOnFocus()"
    />
    <v-text-field
      v-if="isDuckdns"
      :model-value="draft.alias"
      label="Alias DuckDNS"
      :suffix="DUCKDNS"
      hint="Celui que vous avez créé chez DuckDNS."
      persistent-hint
      placeholder="maison"
      persistent-placeholder
      class="mb-4"
      autocapitalize="off"
      autocomplete="off"
      spellcheck="false"
      :error-messages="textsOf(problems, 'name', 'alias')"
      @update:model-value="(alias) => (draft.alias = withoutDuckdns(alias))"
    />
    <v-text-field
      v-else
      v-model="draft.name"
      label="Nom de homebeat"
      hint="L’adresse à ouvrir, au complet."
      persistent-hint
      class="mb-4"
      placeholder="homebeat.maison.example.org"
      autocapitalize="off"
      autocomplete="off"
      spellcheck="false"
      :error-messages="textsOf(problems, 'name')"
    />
    <v-text-field
      v-model="draft.port"
      label="Port de l’accès sécurisé"
      type="number"
      inputmode="numeric"
      :hint="portHint"
      persistent-hint
      class="mb-4"
      :error-messages="portErrors"
    />
    <v-btn
      v-if="check?.free"
      variant="tonal"
      class="mb-4"
      @click="draft.port = String(check.free)"
    >
      Prendre le port {{ check.free }}, qui est libre
    </v-btn>
    <v-radio-group
      :model-value="draft.reach"
      label="D’où l’adresse s’ouvre"
      color="primary"
      @update:model-value="(reach) => reach && (draft.reach = reach)"
    >
      <v-radio value="home" label="De la maison seulement" />
      <v-radio value="internet" label="D’internet aussi, avec un mot de passe" />
    </v-radio-group>
    <template v-if="onInternet">
      <v-text-field
        v-model="password"
        label="Mot de passe de la maison"
        type="password"
        autocomplete="new-password"
        :hint="
          (settings.has_password
            ? 'Enregistré : laissez vide pour le garder. Un autre déconnecte tous les appareils.'
            : 'Au moins 12 caractères.') +
          (overHttp ? ' Il passera en clair sur le réseau de la maison.' : '')
        "
        persistent-hint
        class="mb-4"
        :error-messages="textsOf(problems, 'password')"
      />
      <v-text-field
        v-model="draft.publicPort"
        label="Port ouvert sur la box"
        type="number"
        inputmode="numeric"
        hint="Laissez vide si c’est aussi celui de l’accès sécurisé. homebeat demandera à la box de l’ouvrir."
        persistent-hint
        class="mb-4"
        :error-messages="textsOf(problems, 'public_port')"
      />
    </template>
    <v-checkbox
      :model-value="draft.staging"
      label="Certificats de test, que les navigateurs refusent"
      color="primary"
      @update:model-value="(staging) => (draft.staging = !!staging)"
    />
    <v-alert
      v-if="moves || replaced || reachChanges || (ruleChanges && !keepsRule)"
      type="warning"
      variant="tonal"
      class="mb-4"
    >
      <p v-if="moves">
        L’adresse va changer : les applications installées, les favoris et les codes scannés
        garderont l’ancienne.
      </p>
      <p v-if="reachChanges">
        Les appareils qui connaissent déjà l’adresse peuvent mettre une heure à suivre.
        {{ onInternet || keepsRule ? '' : 'Retirez aussi de la box la règle qui mène à homebeat.' }}
      </p>
      <p v-if="ruleChanges && !keepsRule">
        La règle de la box devra mener le port {{ openedPort }} au port {{ portOf(draft.port) }} de
        homebeat. D’ici là, l’adresse ne s’ouvrira plus, et la box ne se règle peut-être que de la
        maison.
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
