import type { APIRoute } from 'astro';
import commands from '../data/commands.json';
import settings from '../data/settings.json';
import plugins from '../data/plugins.json';
import wallpapers from '../data/wallpapers.json';
import answers from '../data/answers.json';
import { names } from '../themes';
import { PAGES } from '../site';

/** What the prompt knows. It is loaded when somebody uses it. */
const words = commands.words as Record<string, string>, said = answers.answers as Record<string, string>;
export const GET: APIRoute = () => new Response(JSON.stringify({
	pages: PAGES,
	groups: commands.groups.map(g => ({ title: g.title, commands: g.commands.map(c => ({ ...c, words: words[c.name] ?? '' })) })),
	settings: settings.flatMap(g => g.settings),
	plugins: [...plugins.own.map(p => ({ name: p.id, about: p.about, kolahal: false })), ...[...plugins.kolahal.runs, ...plugins.kolahal.partly].map(p => ({ name: p.name, about: p.about, kolahal: true }))],
	wallpapers: wallpapers.filter(w => !w.photo).map(w => ({ id: w.id, title: w.title, about: w.about, params: w.params.map(p => ({ id: p.id, min: p.min, max: p.max })) })),
	themes: names,
	says: { status: said.status, reset: said['config reset'], theme: said['theme nope'], wallpaper: said['wallpaper nope'], unknown: said.xyzzy, reminders: said.reminders, alias: said.alias, history: said.history },
	chaining: commands.chaining,
	// Sums that the demo can't work out itself, as the launcher answered them.
	fixed: Object.fromEntries(['sqrt(2)', 'pi * 2', '255 in hex', '1 GB in MiB', '60 mph to kmh', '2 cups to ml'].map(l => [l.toLowerCase(), said[l]])),
}), { headers: { 'Content-Type': 'application/json' } });
