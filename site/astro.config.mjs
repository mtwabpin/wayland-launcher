// @ts-check
import { defineConfig } from 'astro/config';
import { fileURLToPath } from 'node:url';

// Where the site will be. For another address, change these two, or set SITE_URL and SITE_BASE.
export default defineConfig({
	site: process.env.SITE_URL ?? 'https://mtwabpin.github.io',
	base: process.env.SITE_BASE ?? '/wayland-launcher',
	trailingSlash: 'always',
	devToolbar: { enabled: false },
	server: { port: 4400 },
	// The shaders and their small pictures are those of the launcher itself, two folders up.
	vite: { server: { fs: { allow: [fileURLToPath(new URL('..', import.meta.url))] } }, build: { assetsInlineLimit: 0 } },
});
