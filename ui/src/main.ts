import { createPinia } from 'pinia'
import { createApp } from 'vue'

import App from './App.vue'
import { router } from './router'
import { newVuetify } from './vuetify'
import { startWorker } from './worker'

createApp(App).use(createPinia()).use(router).use(newVuetify()).mount('#app')

if (import.meta.env.PROD) startWorker()
