import { defineStore } from 'pinia'
import { ref } from 'vue'

import { status as fetchStatus, type Status } from '../api/generated'

export const useStatusStore = defineStore('status', () => {
  const status = ref<Status>()
  const unreachable = ref(false)

  async function load() {
    try {
      status.value = await fetchStatus()
      unreachable.value = false
    } catch {
      unreachable.value = true
    }
  }

  return { status, unreachable, load }
})
