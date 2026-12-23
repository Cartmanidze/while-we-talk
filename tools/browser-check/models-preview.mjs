// node models-preview.mjs: pictures of the window «Модели» from synthetic data, on the check server (port 1421).
import { chromium, expect } from '@playwright/test';
import path from 'node:path';

const folder = path.resolve(import.meta.dirname, '../../artifacts/models-window');
const browser = await chromium.launch({ channel: 'chrome', headless: true });
try {
  const external = [];
  async function shoot(name, { width, height }, service, prepare) {
    const page = await browser.newPage({ viewport: { width, height }, deviceScaleFactor: 1.5 });
    await page.route('**/*', route => {
      const url = new URL(route.request().url());
      if (url.hostname === '127.0.0.1') return route.continue();
      external.push(url.origin); return route.abort();
    });
    await page.goto('http://127.0.0.1:1421/tools/browser-check/harness.html');
    await page.getByRole('button', { name: 'Создать комнату', exact: true }).click();
    const app = (call, ...args) => page.evaluate(([call, args]) => window.__SOBESEDNIK_TEST__[call](...args), [call, args]);
    await app('readyProviders');
    await prepare(app);
    await page.getByRole('button', { name: 'Модели', exact: true }).click();
    const dialog = page.getByRole('dialog', { name: 'Модели', exact: true });
    await expect(dialog).toBeVisible();
    if (service) {
      const arrow = dialog.getByRole('button', { name: `Подробнее: ${service}`, exact: true });
      if (await arrow.getAttribute('aria-expanded') === 'false') await arrow.click();
    }
    expect(await dialog.evaluate(element => element.scrollWidth <= element.clientWidth + 1)).toBe(true);
    await page.screenshot({ path: path.join(folder, `built-${name}-${width}.png`) });
    await page.close();
  }
  const states = async app => {
    await app('forcePhase', 'chatgpt', 'unavailable', 'Нет связи с OpenAI');
    await app('forcePhase', 'antigravity', 'signedOut');
  };
  for (const size of [{ width: 1220, height: 820 }, { width: 900, height: 650 }]) {
    await shoot('claude', size, 'Claude Code', states);
    await shoot('chatgpt', size, 'ChatGPT', async app => { await app('forcePhase', 'chatgpt', 'limits'); await app('forcePhase', 'claude', 'missing', 'Файл Claude Code не найден'); });
    await shoot('antigravity', size, 'Antigravity', async app => { await app('forcePhase', 'claude', 'auth'); });
    await shoot('nobody', size, null, async app => { await states(app); await app('chooseNobody'); });
  }
  expect(external).toEqual([]);
  console.log('Saved the pictures of the window «Модели» with synthetic data; no external requests.');
} finally { await browser.close(); }
