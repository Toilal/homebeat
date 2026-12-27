import { defineStore } from 'pinia'
import { ref } from 'vue'

import {
  addDevice,
  devices as fetchDevices,
  discovered as fetchDiscovered,
  removeDevice,
  type Device,
} from '../api/generated'
import { ApiError } from '../api/request'
import { latest } from '../latest'

export const useDevicesStore = defineStore('devices', () => {
  const added = ref<Device[]>([])
  const discovered = ref<Device[]>([])
  const loaded = ref(false)
  const unreachable = ref(false)
  const error = ref('')
  const start = latest()
  const changing = new Set<string>()

  async function load() {
    const isLatest = start()
    try {
      const answers = await Promise.all([fetchDevices(), fetchDiscovered()])
      if (!isLatest()) return
      ;[added.value, discovered.value] = answers
      loaded.value = true
      unreachable.value = false
    } catch {
      if (isLatest()) unreachable.value = true
    }
  }

  /** `done` is the status that tells it was already so, from another page for example. */
  async function change(
    device: Device,
    action: () => Promise<unknown>,
    done: number,
    failure: string,
  ) {
    if (changing.has(device.id)) return
    changing.add(device.id)
    error.value = ''
    try {
      await action()
    } catch (cause) {
      if (!(cause instanceof ApiError && cause.status === done)) error.value = failure
    }
    await load()
    changing.delete(device.id)
  }

  const add = (device: Device) =>
    change(
      device,
      () => addDevice({ id: device.id }),
      409,
      `${device.name} n’a pas pu être ajouté.`,
    )

  const remove = (device: Device) =>
    change(
      device,
      () => removeDevice(device.id),
      404,
      `${device.name} n’a pas pu être retiré.`,
    )

  return { added, discovered, loaded, unreachable, error, load, add, remove }
})
