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

test.each([
  ['add', 201, 409],
  ['remove', 204, 404],
] as const)('a double click to %s is one request', async (action, first, second) => {
  let changes = 0
  vi.stubGlobal('fetch', async (_url: string, init: RequestInit) => {
    if (init.method === 'GET') return Response.json([])
    changes += 1
    return new Response(null, { status: changes === 1 ? first : second })
  })
  const store = useDevicesStore()
  await Promise.all([store[action](plug), store[action](plug)])
  expect(changes).toBe(1)
  expect(store.error).toBe('')
})

test.each([
  ['add', 409, true],
  ['add', 404, false],
  ['add', 500, false],
  ['remove', 404, true],
  ['remove', 500, false],
] as const)('to %s answered by %i, done elsewhere: %s', async (action, status, done) => {
  vi.stubGlobal('fetch', async (_url: string, init: RequestInit) =>
    init.method === 'GET' ? Response.json([]) : new Response('', { status }),
  )
  const store = useDevicesStore()
  await store[action](plug)
  expect(store.error === '').toBe(done)
})
