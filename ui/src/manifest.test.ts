import { expect, test } from 'vitest'

import page from '../index.html?raw'
import text from '../public/manifest.webmanifest?raw'

const manifest = JSON.parse(text)
const files = Object.keys(import.meta.glob('../public/*')).map((path) => path.replace('../public', ''))

test('the manifest has what browsers ask for to install', () => {
  expect(manifest).toMatchObject({ name: 'homebeat', start_url: '/', display: 'standalone' })
  const icons: { src: string; sizes: string; purpose?: string }[] = manifest.icons
  expect(icons.map(({ sizes, purpose = 'any' }) => `${sizes} ${purpose}`)).toEqual([
    '192x192 any',
    '512x512 any',
    '512x512 maskable',
  ])
  for (const { src } of icons) expect(files).toContain(src)
})

test('the page names the manifest and the icons, all there', () => {
  document.head.innerHTML = /<head>(.*)<\/head>/s.exec(page)![1]!
  for (const rel of ['manifest', 'icon', 'apple-touch-icon']) {
    const link = document.querySelector(`link[rel=${rel}]`)
    expect(files).toContain(link?.getAttribute('href'))
  }
})
