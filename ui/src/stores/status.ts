import { defineStore } from 'pinia'
import { ref } from 'vue'

import { api, type Status } from '../api/client'

export const useStatusStore = defineStore('status', () => {
  const status = ref<Status>()
  const unreachable = ref(false)

  async function load() {
    try {
      const { data } = await api.GET('/api/status')
      status.value = data
      unreachable.value = !data
    } catch {
      unreachable.value = true
    }
  }

  return { status, unreachable, load }
})
