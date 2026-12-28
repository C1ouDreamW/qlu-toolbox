import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import { fileURLToPath, URL } from 'node:url'
import desktopPackage from '../../package.json'
import { versionChannel } from '../../packages/release-contract/channel-contract.mjs'

const brand = versionChannel(desktopPackage.version) === 'alpha' ? 'lumatile-alpha.svg' : 'lumatile.svg'

export default defineConfig({
  root: fileURLToPath(new URL('./', import.meta.url)),
  plugins: [vue()],
  base: './',
  build: { outDir: '../../dist-renderer', emptyOutDir: true },
  resolve: {
    alias: {
      '@': fileURLToPath(new URL('./src', import.meta.url)),
      '@branding/logo.svg': fileURLToPath(new URL(`../../packages/branding/${brand}`, import.meta.url)),
    },
  },
})
