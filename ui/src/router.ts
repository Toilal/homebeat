import { createRouter, createWebHistory } from 'vue-router'

import DiscoveryView from './views/DiscoveryView.vue'
import HomeView from './views/HomeView.vue'
import NotFoundView from './views/NotFoundView.vue'

export const router = createRouter({
  history: createWebHistory(),
  routes: [
    { path: '/', name: 'home', component: HomeView },
    { path: '/decouverte', name: 'discovery', component: DiscoveryView },
    { path: '/:path(.*)*', name: 'not-found', component: NotFoundView },
  ],
})
