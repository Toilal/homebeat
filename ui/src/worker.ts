/** What opens the page when homebeat does not answer. Browsers have it over `https` only. */
export async function startWorker() {
  try {
    await navigator.serviceWorker?.register('/sw.js')
  } catch {
    // The page works without it, as with a certificate that is not trusted.
  }
}
