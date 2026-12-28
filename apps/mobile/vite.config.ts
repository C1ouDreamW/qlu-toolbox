import { defineConfig } from 'vite'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import vue from '@vitejs/plugin-vue'
import compatibility from './webview-compatibility.json'
import mobilePackage from './package.json'
import { validateBuildInformation } from '../../packages/release-contract/channel-contract.mjs'

const android = validateBuildInformation(JSON.parse(readFileSync(new URL('./build-info.json', import.meta.url), 'utf8')))
if (android.platform !== 'android' || mobilePackage.version !== android.version) {
  throw new Error('Android Web version is stale; run npm run release:prepare -- --platform android')
}
const brand = android.channel === 'alpha' ? 'lumatile-alpha.svg' : 'lumatile.svg'

export default defineConfig({
  define: { __LUMATILE_BUILD__: JSON.stringify(android) },
  resolve: {
    alias: {
      '@branding/logo.svg': fileURLToPath(new URL(`../../packages/branding/${brand}`, import.meta.url)),
    },
  },
  plugins: [vue(), {
    name: 'lumatile-release-version',
    generateBundle() {
      this.emitFile({ type: 'asset', fileName: 'lumatile-version.json', source: JSON.stringify(android) })
    },
  }],
  base: './',
  build: { target: compatibility.target, cssTarget: compatibility.target },
})
