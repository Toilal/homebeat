import { defineStore } from 'pinia'
import { ref } from 'vue'

import {
  forgetToken,
  setHttpPort,
  setSecure,
  settings as fetchSettings,
  turnSecureOff,
  type NewSecureAccess,
  type Problem,
  type Settings,
} from '../api/generated'
import { ApiError } from '../api/request'
import { latest } from '../latest'

/** Without the port when it is the usual one. */
export const addressOf = (scheme: 'http' | 'https', name: string, port: number) =>
  new URL(`${scheme}://${name}:${port}`).origin

export const useSettingsStore = defineStore('settings', () => {
  const settings = ref<Settings>()
  const unreachable = ref(false)
  /** The page is opened with a name homebeat does not trust. */
  const refused = ref(false)
  const saving = ref(false)
  const error = ref('')
  /** Where to open homebeat after a change that moved it. */
  const moved = ref('')
  const start = latest()

  async function load() {
    const isLatest = start()
    try {
      const answer = await fetchSettings()
      if (!isLatest()) return
      settings.value = answer
      unreachable.value = refused.value = false
    } catch (cause) {
      if (!isLatest()) return
      refused.value = cause instanceof ApiError && cause.status === 403
      unreachable.value = !refused.value
    }
  }

  /** Gives what is wrong in the fields, or none once it is done. */
  async function change(
    action: () => Promise<Settings>,
    move: (before: Settings, after: Settings) => string | undefined,
  ): Promise<Problem[] | undefined> {
    const before = settings.value
    if (saving.value || !before) return []
    saving.value = true
    error.value = ''
    try {
      const after = await action()
      // An answer asked for before the change would bring the old settings back.
      start()
      settings.value = after
      moved.value = move(before, after) ?? moved.value
      return undefined
    } catch (cause) {
      if (cause instanceof ApiError && cause.status === 422) return JSON.parse(cause.body)
      error.value = 'Les réglages n’ont pas pu être enregistrés.'
      return []
    } finally {
      saving.value = false
    }
  }

  const httpAddress = ({ forced_port, http_port }: Settings) =>
    addressOf('http', location.hostname, forced_port ?? http_port)

  const saveHttpPort = (port: number) =>
    change(
      () => setHttpPort({ port }),
      (before, after) =>
        httpAddress(before) === httpAddress(after) ? undefined : httpAddress(after),
    )

  const saveSecure = (secure: NewSecureAccess) =>
    change(
      () => setSecure(secure),
      ({ secure: before }, { secure: after }) => {
        if (!before?.on || !after) return
        const isSame = before.name === after.name && before.port === after.port
        return isSame ? undefined : addressOf('https', after.name, after.port)
      },
    )

  const turnOff = () =>
    change(turnSecureOff, (_before, after) =>
      location.protocol === 'https:' ? httpAddress(after) : '',
    )

  const forget = () => change(forgetToken, () => undefined)

  return {
    settings,
    unreachable,
    refused,
    saving,
    error,
    moved,
    load,
    saveHttpPort,
    saveSecure,
    turnOff,
    forget,
  }
})
