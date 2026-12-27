// Keeps the page and what it loads, to open when homebeat does not answer.
// Nothing of the API is kept: those requests are left to the browser.
const CACHE = 'homebeat'
const PAGE = '/'
/** How long homebeat has to answer, in ms: away from home, a request can stay without an end. */
const PATIENCE = 3000

self.addEventListener('install', (event) => {
  event.waitUntil(fetch(PAGE).then(keep).then(() => self.skipWaiting()))
})

self.addEventListener('fetch', (event) => {
  const { request } = event
  const { origin, pathname } = new URL(request.url)
  if (request.method !== 'GET' || origin !== self.location.origin) return
  if (pathname.startsWith('/assets/')) {
    event.respondWith(kept(request).then((asset) => asset ?? fetch(request)))
  } else if (request.mode === 'navigate' && !/^\/(api\/|health$)/.test(pathname)) {
    const answer = fetch(request)
    // Cloned at once: the browser empties the answer it is given.
    const copy = answer.then((response) => response.clone())
    event.waitUntil(copy.then(keep).catch(() => {}))
    event.respondWith(page(answer))
  }
})

async function page(answer) {
  const late = new Promise((resolve) => setTimeout(resolve, PATIENCE))
  const inTime = await Promise.race([answer.catch(() => {}), late])
  return inTime ?? (await kept(PAGE)) ?? answer
}

async function kept(request) {
  return (await caches.open(CACHE)).match(request)
}

/** Every address gives the same page, which names all its assets: none is loaded later. */
async function keep(response) {
  if (!response.ok || !response.headers.get('content-type')?.startsWith('text/html')) return
  const cache = await caches.open(CACHE)
  const html = await response.clone().text()
  const assets = new Set(html.match(/\/assets\/[^"]+/g))
  const missing = []
  for (const asset of assets) if (!(await cache.match(asset))) missing.push(asset)
  // The page comes last: the one kept always has its assets.
  await cache.addAll(missing)
  await cache.put(PAGE, response)
  for (const { url } of await cache.keys()) {
    const { pathname } = new URL(url)
    if (pathname !== PAGE && !assets.has(pathname)) await cache.delete(url)
  }
}
