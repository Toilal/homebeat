<script setup lang="ts">
import { mdiCog, mdiHomeVariant, mdiRadar } from '@mdi/js'
import { computed, onMounted, onUnmounted, watch, watchEffect } from 'vue'
import { useDisplay, useTheme } from 'vuetify'

import SignIn from './components/SignIn.vue'
import { follow } from './follow'
import { retryWhile } from './retry'
import { useDevicesStore } from './stores/devices'
import { useStatusStore } from './stores/status'
import { colourPhoneBar, onThemeSaved, savedTheme } from './theme'

const PAGES = [
  { to: '/', title: 'Maison', icon: mdiHomeVariant },
  { to: '/decouverte', title: 'Découverte', icon: mdiRadar },
  { to: '/parametres', title: 'Paramètres', icon: mdiCog },
]

const { xs: phone } = useDisplay()
const status = useStatusStore()
const devices = useDevicesStore()

const theme = useTheme()
watchEffect(() => colourPhoneBar(String(theme.current.value.colors.surface)))

const load = () => Promise.all([status.load(), devices.load()])
retryWhile(
  computed(() => !status.locked && (status.unreachable || devices.unreachable)),
  load,
)

let stopFollowing = () => {}
let stopTheme = () => {}
watch(
  () => status.locked,
  (locked) => {
    devices.error = ''
    stopFollowing()
    stopFollowing = locked ? () => {} : follow(load)
  },
)
onMounted(() => {
  stopFollowing = follow(load)
  stopTheme = onThemeSaved(() => theme.change(savedTheme()))
})
onUnmounted(() => {
  stopFollowing()
  stopTheme()
})
</script>

<template>
  <v-app>
    <v-app-bar flat border="b">
      <v-app-bar-title>
        <RouterLink to="/" class="text-primary font-weight-bold text-decoration-none">
          homebeat
        </RouterLink>
      </v-app-bar-title>
      <nav v-if="!phone && !status.locked" class="d-flex ga-1 me-2">
        <v-btn
          v-for="page in PAGES"
          :key="page.to"
          :to="page.to"
          :text="page.title"
          :prepend-icon="page.icon"
          color="primary"
        />
      </nav>
    </v-app-bar>
    <v-bottom-navigation v-if="phone && !status.locked" tag="nav" grow color="primary">
      <v-btn v-for="page in PAGES" :key="page.to" :to="page.to">
        <v-icon :icon="page.icon" />
        <span>{{ page.title }}</span>
      </v-btn>
    </v-bottom-navigation>
    <v-main>
      <v-container max-width="800">
        <v-alert v-if="status.unreachable" type="error" variant="tonal" class="mb-4">
          Le service ne répond pas.
        </v-alert>
        <v-alert v-if="devices.error && !status.locked" type="error" variant="tonal" class="any-wrap mb-4">
          {{ devices.error }}
        </v-alert>
        <SignIn v-if="status.locked" :entered="status.load" />
        <RouterView v-else />
        <footer v-if="!status.locked" class="mt-8 text-body-small">
          <span v-if="status.status && !status.unreachable" class="text-medium-emphasis">
            Version {{ status.status.version }}
          </span>
        </footer>
      </v-container>
    </v-main>
  </v-app>
</template>
