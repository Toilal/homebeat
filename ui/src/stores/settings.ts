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
  type SecureAccess,
  type Settings,
} from '../api/generated'
import { ApiError } from '../api/request'
import { latest } from '../latest'
import { useStatusStore } from './status'

/** Without the port when it is the usual one. */
export const addressOf = (scheme: 'http' | 'https', name: string, port: number) =>
  new URL(`${scheme}://${name}:${port}`).origin

const addressOfSecure = ({ name, port, reach, public_port }: SecureAccess) =>
  addressOf('https', name, (reach === 'internet' && public_port) || port)

export const useSettingsStore = defineStore('settings', () => {
  const settings = ref<Settings>()
  const unreachable = ref(false)
  /** The page is opened with a name homebeat does not trust. */
  const refused = ref(false)
  const saving = ref(false)
  const error = ref('')
  /** Where to open homebeat after a change that moved it: at once, or `later` in place of `now`. */
  const moved = ref<{ now: string; later?: string }>()
  const status = useStatusStore()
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
    move: (before: Settings, after: Settings) => typeof moved.value = () => moved.value,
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
      moved.value = move(before, after)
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
        httpAddress(before) === httpAddress(after)
          ? moved.value
          : { now: httpAddress(after) },
    )

  function saveSecure(secure: NewSecureAccess) {
    const hadCertificate = Boolean(status.status?.https?.address)
    return change(
      () => setSecure(secure),
      (all, now) => {
        const [before, after] = [all.secure, now.secure]
        if (!before?.on || !after) return
        const isSameName = before.name === after.name
        const address = addressOfSecure(after)
        if (address === addressOfSecure(before)) return moved.value
        // Only a certificate there already opens it at once.
        return hadCertificate && isSameName && before.staging === after.staging
          ? { now: address }
          : { now: httpAddress(now), later: address }
      },
    )
  }

  const turnOff = () =>
    change(turnSecureOff, (_before, after) =>
      location.protocol === 'https:' ? { now: httpAddress(after) } : undefined,
    )

  const forget = () => change(forgetToken)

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
