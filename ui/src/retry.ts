import { watch, type Ref } from 'vue'

const RETRY_AFTER = 2000

/** For as long as `failing`, calls `load` again, some time after each of its ends. */
export function retryWhile(failing: Ref<boolean>, load: () => Promise<unknown>) {
  watch(failing, async (now, _before, onCleanup) => {
    let over = !now
    onCleanup(() => (over = true))
    while (!over) {
      await new Promise((resolve) => setTimeout(resolve, RETRY_AFTER))
      if (!over) await load()
    }
  })
}
