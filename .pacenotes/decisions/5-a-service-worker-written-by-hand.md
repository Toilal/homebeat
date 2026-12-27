---
issue: 5
date: 2026-12-27
paths: ["ui/public/sw.js"]
---
# A service worker written by hand

**Why**: The installed application has one page and a few assets to keep, all named by the page: about fifty lines, with their tests, that never touch the API.

**Ruled out**: - `vite-plugin-pwa` and Workbox: many packages to follow for that. - No worker at all: Chrome would install homebeat as well, but show its own error page away from home.
