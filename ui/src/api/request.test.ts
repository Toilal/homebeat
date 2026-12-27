import { afterEach, expect, test, vi } from 'vitest'

import { request } from './request'

afterEach(() => vi.unstubAllGlobals())

function answer(body: string | null, status: number) {
  vi.stubGlobal('fetch', async () => new Response(body, { status }))
}

test('gives the parsed body', async () => {
  answer('{"on":true}', 200)
  expect(await request('/api/x')).toEqual({ on: true })
})

test('accepts an empty answer', async () => {
  answer(null, 204)
  expect(await request('/api/x')).toBeUndefined()
})

test.each([404, 500])('throws on a %i', async (status) => {
  answer('broken', status)
  await expect(request('/api/x')).rejects.toMatchObject({ status, body: 'broken' })
})
