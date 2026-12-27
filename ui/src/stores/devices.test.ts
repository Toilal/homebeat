import { createPinia, setActivePinia } from 'pinia'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'

import type { Device } from '../api/generated'
import { useDevicesStore } from './devices'
import { useStatusStore } from './status'

const plug = { id: 'plug', name: 'Prise', category: 'plug' } as Device

beforeEach(() => setActivePinia(createPinia()))
afterEach(() => vi.unstubAllGlobals())

test('a late answer does not replace a newer one', async () => {
  const answers: ((body: unknown) => void)[] = []
  vi.stubGlobal(
    'fetch',
    () => new Promise((resolve) => answers.push((body) => resolve(Response.json(body)))),
  )
  const devices = useDevicesStore()
  const status = useStatusStore()
  const loads = [devices.load(), devices.load(), status.load(), status.load()]
  const [oldAdded, oldDiscovered, added, discovered, oldStatus, newStatus] = answers
  added!([plug])
  discovered!([])
  newStatus!({ version: 'new' })
  await Promise.all([loads[1], loads[3]])
  oldAdded!([])
  oldDiscovered!([plug])
  oldStatus!({ version: 'old' })
  await Promise.all(loads)
  expect([devices.added, devices.discovered]).toEqual([[plug], []])
  expect(status.status?.version).toBe('new')
})
