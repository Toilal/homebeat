import { ref } from 'vue'

import { domains, type Problem } from './api/generated'
import { ApiError } from './api/request'
import { latest } from './latest'

/** A little more than homebeat gives deSEC to answer, in ms */
const PATIENCE = 15_000

/** The domains of a deSEC account, looked up from its token. */
export function domainsOfAccount() {
  const found = ref<string[]>([])
  const state = ref<'idle' | 'looking' | 'found' | 'unavailable'>('idle')
  const start = latest()

  /** What is still looked for is no longer waited for. */
  function cancel() {
    start()
    if (state.value === 'looking') state.value = 'idle'
  }

  /** With the token kept when there is none. Gives what is wrong with it. */
  async function lookUp(token: string | null): Promise<Problem[]> {
    const isLatest = start()
    found.value = []
    state.value = 'looking'
    try {
      const answer = await domains({ token }, { signal: AbortSignal.timeout(PATIENCE) })
      if (isLatest()) [found.value, state.value] = [answer, 'found']
    } catch (cause) {
      if (!isLatest()) return []
      const isRefused = cause instanceof ApiError && cause.status === 422
      state.value = isRefused ? 'idle' : 'unavailable'
      if (isRefused) return JSON.parse(cause.body)
    }
    return []
  }

  return { found, state, lookUp, cancel }
}

/** The one a name is in, or the only one there is when there is no name yet. */
export function domainFor(name: string, domains: string[]) {
  const tidied = name.trim().toLowerCase()
  const fitting = domains.filter((domain) => !tidied || `.${tidied}`.endsWith(`.${domain}`))
  return fitting.length === 1 ? fitting[0] : undefined
}
