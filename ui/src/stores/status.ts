import { defineStore } from 'pinia'
import { ref } from 'vue'

import { status as fetchStatus, type Status } from '../api/generated'
import { latest } from '../latest'

export const useStatusStore = defineStore('status', () => {
  const status = ref<Status>()
  const unreachable = ref(false)
  const start = latest()

  async function load() {
    const isLatest = start()
    try {
      const answer = await fetchStatus()
      if (!isLatest()) return
      status.value = answer
      unreachable.value = false
    } catch {
      if (isLatest()) unreachable.value = true
    }
  }

  return { status, unreachable, load }
})
