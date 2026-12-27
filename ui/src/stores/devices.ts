import { defineStore } from 'pinia'
import { ref } from 'vue'

import {
  addDevice,
  devices as fetchDevices,
  discovered as fetchDiscovered,
  removeDevice,
  type Device,
} from '../api/generated'
import { latest } from '../latest'

export const useDevicesStore = defineStore('devices', () => {
  const added = ref<Device[]>([])
  const discovered = ref<Device[]>([])
  const loaded = ref(false)
  const error = ref('')
  const start = latest()

  async function load() {
    const isLatest = start()
    try {
      const answers = await Promise.all([fetchDevices(), fetchDiscovered()])
      if (!isLatest()) return
      ;[added.value, discovered.value] = answers
      loaded.value = true
    } catch {
      // The footer tells that the service does not answer.
    }
  }

  async function change(action: () => Promise<unknown>, failure: string) {
    error.value = ''
    try {
      await action()
    } catch {
      error.value = failure
    }
    await load()
  }

  const add = (device: Device) =>
    change(() => addDevice({ id: device.id }), `${device.name} n’a pas pu être ajouté.`)

  const remove = (device: Device) =>
    change(() => removeDevice(device.id), `${device.name} n’a pas pu être retiré.`)

  return { added, discovered, loaded, error, load, add, remove }
})
