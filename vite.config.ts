import { defineConfig, type Plugin } from 'vite';
import react from '@vitejs/plugin-react';

/** The browser checks in tools/browser-check load their test page from port 1421; the app itself runs on 1420.
 *  A file saved during a run must not reload a check in flight, so the server on 1421 pushes nothing
 *  into open pages. A page opened after the save still gets the new code. */
const browserCheckServer: Plugin = {
  name: 'browser-check-server',
  config: config => (config.server?.port === 1421 ? { server: { hmr: false } } : undefined),
};

export default defineConfig({
  plugins: [browserCheckServer, react()],
  clearScreen: false,
  server: { port: 1420, strictPort: true, watch: { ignored: ['**/src-tauri/**', '**/artifacts/**', '**/desktop-dist/**', '**/night-dist/**'] } },
  // The answer in a window of its own has its own page.
  build: { target: 'es2022', rolldownOptions: { input: ['index.html', 'answer.html'] } },
});
