import { afterEach, beforeEach, expect, test, vi } from 'vitest'

import script from '../public/sw.js?raw'

const HOME = 'https://home.example.org'
const page = (version: string) =>
  new Response(`<script src="/assets/${version}.js"></script><link href="/assets/${version}.css">`, {
    headers: { 'content-type': 'text/html' },
  })

let kept: Map<string, Response>
let served: (path: string) => Promise<Response>
let listeners: Record<string, (event: unknown) => void>
let pending: Promise<unknown>[]

const pathOf = (request: string | { url: string }) =>
  new URL(typeof request === 'string' ? request : request.url, HOME).pathname

beforeEach(() => {
  vi.useFakeTimers()
  kept = new Map()
  pending = []
  listeners = {}
  const cache = {
    match: async (request: string | { url: string }) => kept.get(pathOf(request))?.clone(),
    put: async (path: string, response: Response) => void kept.set(pathOf(path), response),
    delete: async (path: string) => kept.delete(pathOf(path)),
    keys: async () => [...kept.keys()].map((path) => ({ url: HOME + path })),
    addAll: async (paths: string[]) => {
      const answers = await Promise.all(paths.map((path) => served(path)))
      if (!answers.every(({ ok }) => ok)) throw new TypeError('not all of them')
      paths.forEach((path, index) => kept.set(path, answers[index]!))
    },
  }
  const self = {
    addEventListener: (name: string, listener: (event: unknown) => void) => {
      listeners[name] = listener
    },
    skipWaiting: async () => {},
    location: new URL(HOME),
  }
  new Function('self', 'caches', 'fetch', script)(
    self,
    { open: async () => cache },
    (request: string | { url: string }) => served(pathOf(request)),
  )
})

afterEach(() => vi.useRealTimers())

const settled = () => Promise.allSettled(pending)

/** The answer of the worker, or undefined when it leaves the request to the browser. */
function ask(path: string, { mode = 'navigate', method = 'GET', origin = HOME } = {}) {
  let answer: Promise<Response> | undefined
  listeners.fetch!({
    request: { url: origin + path, mode, method },
    respondWith: (given: Promise<Response>) => (answer = given),
    waitUntil: (work: Promise<unknown>) => pending.push(work),
  })
  return answer
}

async function install(version: string) {
  serve(version)
  listeners.install!({ waitUntil: (work: Promise<unknown>) => pending.push(work) })
  await settled()
}

function serve(version: string) {
  served = async (path) =>
    path.startsWith('/assets/')
      ? new Response(path, { status: path.includes(version) ? 200 : 404 })
      : page(version)
}

const nobody = async () => {
  throw new TypeError('network')
}

test('the page and its assets are kept, to open without homebeat', async () => {
  await install('one')
  served = nobody
  const answer = await ask('/parametres')!
  expect(await answer.text()).toContain('/assets/one.js')
  for (const asset of ['/assets/one.js', '/assets/one.css']) {
    expect(await (await ask(asset, { mode: 'no-cors' })!).text()).toBe(asset)
  }
})

test('a homebeat that takes too long is not waited for', async () => {
  await install('one')
  served = () => new Promise(() => {})
  const answer = ask('/')!
  await vi.advanceTimersByTimeAsync(3000)
  expect(await (await answer).text()).toContain('/assets/one.js')
})

test('without a page kept, homebeat is waited for', async () => {
  let give: (response: Response) => void
  served = () => new Promise((resolve) => (give = resolve))
  const answer = ask('/')!
  await vi.advanceTimersByTimeAsync(10_000)
  give!(new Response('late'))
  expect(await (await answer).text()).toBe('late')
})

test('a new version shows at once, and the assets of the former one are dropped', async () => {
  await install('one')
  serve('two')
  expect(await (await ask('/')!).text()).toContain('/assets/two.js')
  await settled()
  expect([...kept.keys()].sort()).toEqual(['/', '/assets/two.css', '/assets/two.js'])
})

test('a version whose assets cannot all be had does not replace the one kept', async () => {
  await install('one')
  served = async (path) => (path === '/assets/two.css' ? nobody() : page('two'))
  await ask('/')
  await settled()
  served = nobody
  expect(await (await ask('/')!).text()).toContain('/assets/one.js')
  expect([...kept.keys()].sort()).toEqual(['/', '/assets/one.css', '/assets/one.js'])
})

test('what is not the page is not kept in its place', async () => {
  await install('one')
  for (const answer of [
    new Response('{}', { headers: { 'content-type': 'application/json' } }),
    new Response('broken', { status: 500, headers: { 'content-type': 'text/html' } }),
  ]) {
    served = async () => answer
    await ask('/')
    await settled()
  }
  expect(await kept.get('/')!.clone().text()).toContain('/assets/one.js')
})

test('the API and other hosts are left to the browser', async () => {
  await install('one')
  const before = [...kept.keys()]
  served = async () => Response.json({})
  for (const path of ['/api/status', '/api/devices', '/api/events', '/health']) {
    expect(ask(path)).toBeUndefined()
    expect(ask(path, { mode: 'cors' })).toBeUndefined()
  }
  expect(ask('/api/devices', { method: 'POST', mode: 'cors' })).toBeUndefined()
  expect(ask('/assets/one.js', { origin: 'https://other.example.org' })).toBeUndefined()
  await settled()
  expect([...kept.keys()]).toEqual(before)
})
