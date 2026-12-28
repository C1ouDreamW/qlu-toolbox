import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import { readFileSync } from 'node:fs'
import { fileURLToPath, URL } from 'node:url'
import desktopPackage from '../../package.json'
import { versionChannel } from '../../packages/release-contract/channel-contract.mjs'

const version: string = process.env.TAURI_ENV_PLATFORM
  ? JSON.parse(readFileSync(new URL('./src-tauri/build-info.json', import.meta.url), 'utf8')).version
  : desktopPackage.version
const brand = versionChannel(version) === 'alpha' ? 'lumatile-alpha.svg' : 'lumatile.svg'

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
