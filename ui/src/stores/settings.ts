import { defineStore } from 'pinia'
import { computed, ref, watchEffect } from 'vue'

import {
  forgetPublicUrl as dropPublicUrl,
  forgetToken,
  setHttpPort,
  setPublicUrl,
  setSecure,
  settings as fetchSettings,
  turnSecureOff,
  type NewPublicUrl,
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

/** What an address waits for before it opens */
type Condition = 'certificate' | 'rule' | 'name'

export const useSettingsStore = defineStore('settings', () => {
  const settings = ref<Settings>()
  const unreachable = ref(false)
  /** The page is opened with a name homebeat does not trust. */
  const refused = ref(false)
  const saving = ref(false)
  const error = ref('')
  /** Where to open homebeat after a change that moved it: at once, or `later` in place of `now`. */
  const move = ref<{ now?: string; later?: string; once?: Condition }>()
  const status = useStatusStore()
  /** Kept once the secure access is off: the page may still be open there. */
  const localAddress = ref<string>()
  watchEffect(() => {
    localAddress.value = status.status?.https?.internet?.local_address ?? localAddress.value
  })
  /** From the internet, the name leads to the box, which never opens the `http` port. */
  const httpAddress = computed(() => {
    if (!settings.value) return ''
    const { forced_port, http_port, secure } = settings.value
    const isByName = location.protocol === 'https:' || location.hostname === secure?.name
    const host = (isByName && localAddress.value) || location.hostname
    return addressOf('http', host, forced_port ?? http_port)
  })
  const moved = computed(
    () => move.value && { ...move.value, now: move.value.now ?? httpAddress.value },
  )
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
    movedBy: (before: Settings, after: Settings) => typeof move.value = () => move.value,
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
      move.value = movedBy(before, after)
      return undefined
    } catch (cause) {
      if (cause instanceof ApiError && cause.status === 422) return JSON.parse(cause.body)
      error.value = 'Les réglages n’ont pas pu être enregistrés.'
      return []
    } finally {
      saving.value = false
    }
  }

  const httpPort = ({ forced_port, http_port }: Settings) => forced_port ?? http_port

  const saveHttpPort = (port: number) =>
    change(
      () => setHttpPort({ port }),
      (before, after) =>
        httpPort(before) === httpPort(after) ? move.value : {},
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
        const isReachSame = before.reach === after.reach
        const isMoved = address !== addressOfSecure(before)
        const needsRule = after.reach === 'internet' && before.port !== after.port
        if (!isMoved && isReachSame && !needsRule) return move.value
        // Only a certificate there already opens it at once.
        if (!hadCertificate || !isSameName || before.staging !== after.staging)
          return { later: address, once: 'certificate' }
        if (after.reach === 'internet') return { later: address, once: 'rule' }
        return isReachSame ? { now: address } : { later: address, once: 'name' }
      },
    )
  }

  const turnOff = () =>
    change(turnSecureOff, () => (location.protocol === 'https:' ? {} : undefined))

  const forget = () => change(forgetToken)

  const savePublicUrl = (url: NewPublicUrl) => change(() => setPublicUrl(url))

  const forgetPublicUrl = () => change(dropPublicUrl)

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
    savePublicUrl,
    forgetPublicUrl,
  }
})
