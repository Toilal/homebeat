import { computed, nextTick, ref, watch, type Ref } from 'vue'

/** What is typed in a form. It follows what is saved until something else is typed. */
export function draftOf<T extends object>(saved: () => T) {
  const draft = ref(saved()) as Ref<T>
  let before = JSON.stringify(draft.value)
  const follow = (now: T) => {
    before = JSON.stringify(now)
    draft.value = now
  }
  watch(saved, (now) => {
    if (JSON.stringify(draft.value) === before) follow(now)
    else before = JSON.stringify(now)
  })
  /** Once saved, what was typed is as the service has tidied it. */
  async function settle() {
    await nextTick()
    follow(saved())
  }
  const edited = computed(() => JSON.stringify(draft.value) !== JSON.stringify(saved()))
  return { draft, edited, settle }
}
