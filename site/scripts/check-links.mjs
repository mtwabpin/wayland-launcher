// After the build: every link inside the site leads somewhere, also those to a part of a page, and no page loads anything from another server.
import { readFileSync, readdirSync, existsSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

const dist = fileURLToPath(new URL('../dist', import.meta.url)), base = (process.env.SITE_BASE ?? '/wayland-launcher').replace(/\/$/, '');
const pages = readdirSync(dist, { recursive: true }).filter(f => f.endsWith('.html')), ids = new Map(), wrong = [];
const read = f => readFileSync(join(dist, f), 'utf8');
for (const f of pages) ids.set(f, new Set([...read(f).matchAll(/\sid="([^"]+)"/g)].map(m => m[1])));
let links = 0;
for (const f of pages) {
	const here = `${base}/${relative(dist, join(dist, f)).replace(/index\.html$/, '')}`, html = read(f);
	const seen = ids.get(f); if ((html.match(/\sid="/g) ?? []).length !== seen.size) wrong.push(`${f}: an id is there twice`);
	for (const [, tag, name, value] of html.matchAll(/<(\w+)[^>]*?\s(href|src)="([^"]*)"/g)) {
		if (/^https?:/.test(value)) { if (tag !== 'a' && !/rel="canonical"/.test(html.slice(html.indexOf(value) - 60, html.indexOf(value)))) wrong.push(`${f}: <${tag}> loads ${value}`); continue; }
		if (/^(data|mailto):/.test(value) || (tag === 'use')) continue;
		links++;
		const url = new URL(value.replaceAll('&amp;', '&'), `http://x${here}`);
		if (!url.pathname.startsWith(`${base}/`)) { wrong.push(`${f}: ${value} is outside of ${base}/`); continue; }
		let path = decodeURIComponent(url.pathname.slice(base.length + 1)); if (path === '' || path.endsWith('/')) path += 'index.html';
		if (!existsSync(join(dist, path)) || !statSync(join(dist, path)).isFile()) { wrong.push(`${f}: ${value} leads nowhere`); continue; }
		const part = decodeURIComponent(url.hash.slice(1));
		if (part && path.endsWith('.html') && !ids.get(path).has(part)) wrong.push(`${f}: ${value}, there is no such part`);
	}
}
for (const f of readdirSync(dist, { recursive: true }).filter(f => f.endsWith('.css'))) for (const [, url] of read(f).matchAll(/url\(["']?(https?:[^)"']+)/g)) wrong.push(`${f} loads ${url}`);
if (wrong.length) { console.error(wrong.join('\n')); process.exit(1); }
console.log(`${links} links in ${pages.length} pages lead somewhere, and nothing is loaded from elsewhere.`);
