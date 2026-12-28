import { defineStore } from 'pinia'
import { ref } from 'vue'

import { status as fetchStatus, type Status } from '../api/generated'
import { ApiError } from '../api/request'
import { latest } from '../latest'

export const useStatusStore = defineStore('status', () => {
  const status = ref<Status>()
  const unreachable = ref(false)
  /** The password of the home is asked before anything else. */
  const locked = ref(false)
  const start = latest()

  async function load() {
    const isLatest = start()
    try {
      const answer = await fetchStatus()
      if (!isLatest()) return
      status.value = answer
      unreachable.value = locked.value = false
    } catch (cause) {
      if (!isLatest()) return
      locked.value = cause instanceof ApiError && cause.status === 401
      unreachable.value = !locked.value
    }
  }

  return { status, unreachable, locked, load }
})
