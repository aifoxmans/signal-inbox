import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import { readFileSync } from 'node:fs';
import { marked } from 'marked';

// Pre-render the same public Markdown served to integrations. Only repository
// content is parsed here. Site-specific values are substituted as text in the browser.
function guide(html: string) {
  if (!html.includes('<!--webchat-guide-->')) return html;
  const markdown = readFileSync('public/docs/webchat.md', 'utf8');
  const ids = ['widget', 'controls', 'h5', 'identity', 'mini', 'api', 'files', 'verify'];
  const nav: string[] = [];
  const body = marked.parse(markdown, { async: false }).replace(/<h2>([^<]+)<\/h2>/g, (_, label) => {
    const id = ids[nav.length];
    nav.push(`<a href="#${id}"><span>${String(nav.length + 1).padStart(2, '0')}</span>${label}</a>`);
    return `<h2 id="${id}">${label}</h2>`;
  });
  if (nav.length !== ids.length) throw new Error('Update the public guide navigation');
  const first = body.indexOf('<h2');
  return html
    .replace('<!--intro-->', () => body.slice(0, first))
    .replace('<!--webchat-guide-->', () => body.slice(first))
    .replace('<!--contents-->', () => nav.join(''));
}
export default defineConfig({
  plugins: [react(), { name: 'webchat-guide', transformIndexHtml: { order: 'pre', handler: guide } }],
  server: {
    port: 5173,
    proxy: {
      '/ws': { target: 'http://localhost:8080', ws: true },
      '/socket.io': { target: 'http://localhost:8080', ws: true },
      '/api': 'http://localhost:8080',
      '/onebot': { target: 'http://localhost:8080', ws: true },
      '/healthz': 'http://localhost:8080',
    },
  },
  build: {
    chunkSizeWarningLimit: 800,
    rollupOptions: { input: ['index.html', 'docs/webchat/index.html'] },
  },
});
