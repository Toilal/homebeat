import { ref, watch, type Ref } from 'vue'

/** What is typed in a form. It follows what is saved until something else is typed. */
export function draftOf<T extends object>(saved: () => T) {
  const draft = ref(saved()) as Ref<T>
  let before = JSON.stringify(draft.value)
  watch(saved, (now) => {
    const untouched = JSON.stringify(draft.value) === before
    before = JSON.stringify(now)
    if (untouched) draft.value = now
  })
  return draft
}
