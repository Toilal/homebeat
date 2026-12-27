import { defineConfig } from 'orval'

export default defineConfig({
  homebeat: {
    input: 'openapi.json',
    output: {
      target: 'src/api/generated.ts',
      client: 'fetch',
      urlEncodeParameters: true,
      override: {
        mutator: { path: 'src/api/request.ts', name: 'request' },
        fetch: { includeHttpResponseReturnType: false },
      },
    },
  },
})
