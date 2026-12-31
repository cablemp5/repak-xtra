import { fileURLToPath } from 'node:url'
import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import packageJson from './package.json'
import lucideSwap from './src/custom/icons/vitePlugin' // repakxtra: Lucide icons

export default defineConfig({
  cacheDir: 'node_modules/.vite-app', // repakxtra: checks use separate caches while the dev app is running
  define: {
    '__APP_VERSION__': JSON.stringify(packageJson.version),
  },
  plugins: [
    lucideSwap(),
    {
      // repakxtra: edition.json in every build: installed copies check it in an update ZIP
      name: 'edition-json',
      generateBundle() {
        this.emitFile({ type: 'asset', fileName: 'edition.json', source: JSON.stringify({ edition: 'standard' }) })
      },
    },
    // repakxtra: the browser-preview mock (src/dev) is empty in the app's build, so none of its local fixtures and
    // preview PNGs get bundled
    { name: 'drop-dev-mock', apply: 'build', enforce: 'pre', load: (id: string) => (/[\/]src[\/]dev[\/]mockBackend\.ts$/.test(id) ? 'export {}' : null) },
    {
      // Vite builds a worker apart from the app, with a second copy of three.js: as a chunk of the app's own build it shares the first
      name: 'dance-worker-chunk',
      apply: 'build',
      enforce: 'pre',
      transform(code, id) {
        if (!/[\\/]viewer3d[\\/]offlineDance\.ts$/.test(id)) return null
        const url = "new URL('./dance.worker.ts', import.meta.url)"
        if (!code.includes(url)) this.error('the dance worker is started another way now')
        const ref = this.emitFile({ type: 'chunk', id: fileURLToPath(new URL('./src/custom/viewer3d/dance.worker.ts', import.meta.url)), name: 'dance.worker' })
        return { code: code.replace(url, `import.meta.ROLLUP_FILE_URL_${ref}`), map: null }
      },
    },
    react(),
  ],
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    // Handle SPA routes for secondary windows
    historyApiFallback: true,
  },
  // Ensure all routes serve index.html
  appType: 'spa',
  envPrefix: ['VITE_', 'TAURI_'],
  build: {
    target: ['es2021', 'chrome100', 'safari13'],
    minify: !process.env.TAURI_DEBUG ? 'esbuild' : false,
    sourcemap: !!process.env.TAURI_DEBUG,
    outDir: 'dist',
    chunkSizeWarningLimit: 1000, // Increase limit to 1000 kB
  },
})
