import { onScopeDispose, ref, watch } from 'vue'

import { checkPort, type PortCheck } from './api/generated'
import { latest } from './latest'

/** Until nothing more is typed, in ms */
const PAUSE = 400

/** Whether the machine has the port typed, or none when there is nothing to check. */
export function portCheckOf(port: () => number | undefined) {
  const check = ref<PortCheck>()
  const checking = ref(false)
  const start = latest()
  let timer: ReturnType<typeof setTimeout> | undefined
  onScopeDispose(() => clearTimeout(timer))

  watch(
    port,
    (typed) => {
      const isLatest = start()
      clearTimeout(timer)
      check.value = undefined
      checking.value = Boolean(typed)
      if (!typed) return
      timer = setTimeout(async () => {
        // Saving tells it too, when it could not be checked.
        const answer = await checkPort(typed).catch(() => undefined)
        if (isLatest()) [check.value, checking.value] = [answer, false]
      }, PAUSE)
    },
    { immediate: true },
  )
  return { check, checking }
}
