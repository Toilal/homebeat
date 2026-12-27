import { createPinia } from 'pinia'
import { createApp } from 'vue'

import App from './App.vue'
import { router } from './router'
import { newVuetify } from './vuetify'

createApp(App).use(createPinia()).use(router).use(newVuetify()).mount('#app')
