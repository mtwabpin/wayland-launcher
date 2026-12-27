// The prompt. In the demo it answers like the launcher, with its own texts (find.json comes from the real program). In the finder of every page it
// only looks things up on this site.
import { sum, convert, day, find, type Command } from './logic';
import { BIN, commandId, settingId, pluginId, to } from '../site';
import { setTheme } from './theme';

type Setting = { name: string; value: string; label: string; about: string; more: string[] };
type Known = {
	pages: { path: string; title: string; about: string }[]; groups: { title: string; commands: Command[] }[]; settings: Setting[];
	plugins: { name: string; about: string; kolahal: boolean }[]; wallpapers: { id: string; title: string; about: string; params: { id: string; min: number; max: number }[] }[]; themes: string[]; says: Record<string, string>; chaining: string; fixed: Record<string, string>;
};
type Row = { title: string; about?: string; kind: string; icon: string; typed?: number; big?: boolean; href?: string; line?: string; run?: () => void; idle?: boolean };
export type Desk = { wallpaper(id: string | null, params: Record<string, number>): void };

const h = (tag: string, props: Record<string, unknown> = {}, ...children: (Node | string)[]) => {
	const el = document.createElement(tag);
	for (const [k, v] of Object.entries(props)) if (v !== undefined) k in el ? ((el as unknown as Record<string, unknown>)[k] = v) : el.setAttribute(k, String(v));
	el.append(...children);
	return el;
};
const icon = (name: string) => { const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg'), u = document.createElementNS('http://www.w3.org/2000/svg', 'use'); u.setAttribute('href', `#i-${name}`); s.append(u); s.setAttribute('class', 'tile'); s.setAttribute('aria-hidden', 'true'); return s; };
/** Two commands in one line. Behind “$” that is for the shell. */
const chained = (line: string) => !line.startsWith('$') && /\s(&&|\|)(\s|$)/.test(line);
const clock = (d = new Date()) => d.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' });

/** Made up, so that there is something to find. */
const APPS = [['Firefox', 'Web Browser'], ['Files', 'File Manager'], ['Terminal', 'Command line'], ['Text Editor', 'Edit text files'], ['Image Viewer', 'Look at pictures'], ['Music', 'Player'], ['Calculator', 'Sums'], ['Mail', 'Read and write mail']];

let known: Promise<Known> | undefined;
const load = () => (known ??= fetch(to('/find.json')).then(r => { if (!r.ok) throw new Error(String(r.status)); return r.json(); }).catch(e => { known = undefined; throw e; }));

export class Prompt {
	readonly input: HTMLInputElement;
	private list: HTMLElement;
	private log: HTMLElement | null;
	private keys: HTMLElement;
	private rows: Row[] = [];
	private at = -1;
	private data: Known | null = null;
	private before: string[] = [];
	private back = -1;
	private undos: (() => string)[] = [];
	private timers = 0;
	private config: Record<string, string> = { glass: '0.14', 'font.size': '1', 'window.width': '840' };
	desk: Desk | null = null;

	constructor(private root: HTMLElement, private mode: 'demo' | 'find', private leave: () => void = () => {}) {
		this.input = root.querySelector('input')!; this.list = root.querySelector('[role=listbox]')!;
		this.log = root.querySelector('[role=log]'); this.keys = root.querySelector('.keys')!;
		const ready = () => load().then(d => { if (!this.data) { this.data = d; this.look(); } }, () => {});
		this.input.addEventListener('focus', ready, { once: true });
		this.input.addEventListener('input', () => { void ready(); this.back = -1; this.look(); });
		this.input.addEventListener('keydown', e => this.key(e));
		root.querySelector('form')!.addEventListener('submit', e => { e.preventDefault(); void ready().then(() => this.enter()); });
		this.list.addEventListener('pointerdown', e => e.preventDefault()); // the prompt keeps the keyboard
		this.list.addEventListener('click', e => {
			const i = [...this.list.children].indexOf((e.target as HTMLElement).closest('[role=option]')!);
			if (i >= 0 && !(e.target as HTMLElement).closest('a')) { this.at = i; this.enter(); }
		});
		this.hint();
	}

	/** From a button beside the prompt: as if it had been typed. */
	async type(line: string, run: boolean) {
		this.data ??= await load().catch(() => null);
		this.input.value = line; this.look();
		if (run) this.enter();
	}
	clear() { this.input.value = ''; this.look(); }

	// ---------- results ----------
	private look() {
		const text = this.input.value;
		this.rows = text.trim() ? this.results(text.replace(/^\s+/, '')) : [];
		this.at = this.rows.length && !this.rows[0].idle ? 0 : -1;
		this.list.replaceChildren(...this.rows.map((r, i) => {
			const title = h('b', { className: r.big ? 'big' : '' });
			if (r.typed) title.append(h('mark', {}, r.title.slice(0, r.typed)), r.title.slice(r.typed)); else title.append(r.title);
			return h('li', { id: `${this.list.id}-${i}`, role: 'option' }, icon(r.icon), h('span', { className: 'what' }, title, ' ', h('span', { className: 'about' }, r.about ?? '')), h('small', {}, r.kind));
		}));
		const some = this.rows.length > 0;
		this.list.hidden = !some; this.root.classList.toggle('searching', some);
		this.input.setAttribute('aria-expanded', String(some));
		this.choose(this.at);
	}
	private choose(i: number) {
		this.at = i;
		[...this.list.children].forEach((li, n) => li.setAttribute('aria-selected', String(n === i)));
		if (i >= 0) { this.input.setAttribute('aria-activedescendant', `${this.list.id}-${i}`); const li = this.list.children[i] as HTMLElement, box = this.list.parentElement!;
			if (li.offsetTop < box.scrollTop) box.scrollTop = li.offsetTop; else if (li.offsetTop + li.offsetHeight > box.scrollTop + box.clientHeight) box.scrollTop = li.offsetTop + li.offsetHeight - box.clientHeight; }
		else this.input.removeAttribute('aria-activedescendant');
		this.hint();
	}

	private results(text: string): Row[] {
		const out: Row[] = [], d = this.data, typed = text.trim().toLowerCase(), [word, ...more] = typed.split(/\s+/), rest = more.join(' ');
		const commands = d?.groups.flatMap(g => g.commands) ?? [], command = commands.find(c => c.name === text.trim().split(/\s+/)[0]); // “Theme nord” is no command for the launcher either
		const starts = (name: string) => name.toLowerCase().startsWith(typed);
		const pages: Row[] = (d?.pages ?? []).filter(p => typed.length > 1 && (starts(p.title) || p.about.toLowerCase().split(/\W+/).some(w => typed.length > 2 && w.startsWith(typed))))
			.map(p => ({ title: p.title, about: p.about, kind: 'On this site', icon: 'page', typed: starts(p.title) ? typed.length : 0, href: to(p.path) }));
		if (this.mode === 'find') {
			const has = (t: string) => typed.split(/\s+/).every(w => t.toLowerCase().includes(w));
			const settings = d?.settings.filter(s => has(`${s.name} ${s.label}`)) ?? [], plugins = d?.plugins.filter(p => has(p.name)) ?? [], walls = d?.wallpapers.filter(w => has(w.title)) ?? [];
			if (!typed) return [];
			out.push(...pages,
				...find(commands, typed, 5).map(c => ({ title: c.usage, about: c.about, kind: 'Command', icon: 'command', typed: starts(c.name) ? typed.length : 0, href: `${to('/commands/')}#${commandId(c.name)}` })),
				...settings.slice(0, 4).map(s => ({ title: s.name, about: [s.label, s.about].filter(Boolean).join('. '), kind: 'Setting', icon: 'setting', href: `${to('/settings/')}#${settingId(s.name)}` })),
				...walls.slice(0, 3).map(w => ({ title: w.title, about: w.about, kind: 'Wallpaper', icon: 'picture', href: `${to('/wallpapers/')}#${w.id}` })),
				...plugins.slice(0, 4).map(p => ({ title: p.name, about: p.about, kind: p.kolahal ? 'From Kolahal' : 'Plugin', icon: 'plugin', href: `${to('/plugins/')}#${pluginId(p.name, p.kolahal)}` })));
			return out.length || !d ? out : [{ title: `Nothing here is called “${text.trim()}”`, about: 'Try “plugins”, “theme” or “louder”', kind: '', icon: 'search', idle: true }];
		}
		const unit = convert(text), s = unit ? null : sum(text.replace(/^calc /, '')), fixed = d?.fixed[typed], date = day(text), keep = (value: string, about: string, icon = 'sum') => out.push({ title: value, about, kind: 'Keep in log', icon, big: true, line: text });
		if (fixed) keep(fixed, 'Answer'); else if (unit) keep(unit.value, unit.kind); else if (s && 'value' in s) keep(s.value, 'Sum'); else if (date && word !== 'date') keep(date.value, date.about);
		if (text.startsWith('$')) return text.slice(1).trim() ? [{ title: text.slice(1).trim(), about: 'Runs in your shell, output goes into the log', kind: 'Shell', icon: 'shell', line: text }] : [];
		const lines = (names: string[], about: string) => names.map(n => ({ title: `${word} ${n}`, about, kind: 'Command', icon: 'command', typed: `${word} ${n}`.startsWith(typed) ? typed.length : 0, line: `${word} ${n}` }));
		if (command && rest) {
			const choices = word === 'theme' ? d!.themes.flatMap(t => [t, `${t}-light`, `${t}-auto`]) : word === 'wallpaper' ? [...d!.wallpapers.map(w => w.id), 'off'] : [];
			const fit = choices.filter(c => c.startsWith(rest));
			out.push(...(fit.length ? lines(fit.slice(0, 8), command.about) : [{ title: text.trim(), about: command.about, kind: 'Command', icon: 'command', typed: word.length, line: text }]));
			if (word === 'help') out.push(...find(commands, rest, 6).map(c => ({ title: c.usage, about: c.about, kind: 'Command', icon: 'command', line: `help ${c.name}` })));
			return out;
		}
		out.push(...commands.filter(c => starts(c.name)).slice(0, 4).map(c => ({ title: c.name, about: c.about, kind: 'Command', icon: 'command', typed: typed.length, line: c.name })));
		if (typed) out.push(...APPS.filter(([n, a]) => n.toLowerCase().split(' ').some(w => w.startsWith(typed)) || (typed.length > 2 && a.toLowerCase().includes(typed)))
			.map(([n, a]) => ({ title: n, about: a, kind: 'App', icon: 'app', typed: starts(n) ? typed.length : 0, run: () => this.write(n, 'dim', `In the launcher ${n} would open now, and the window would be gone. This is a demo with made-up apps.`) })));
		out.push(...pages.slice(0, 2), ...(d?.wallpapers ?? []).filter(w => typed.length > 1 && starts(w.title)).map(w => ({ title: w.title, about: w.about, kind: 'Wallpaper', icon: 'picture', typed: typed.length, line: `wallpaper ${w.id}` })));
		// What it could have meant. Nobody asked for it, so Enter alone never runs it.
		if (typed.length > 3 && !command && /^[\p{L}-]+$/u.test(typed) && !out.some(r => r.big)) out.push(...find(commands, typed, 3).filter(c => !starts(c.name)).map(c => ({ title: c.name, about: c.about, kind: 'Command', icon: 'command', line: c.name, idle: true })));
		return [...out.slice(0, 7), { title: `Search the web for “${text.trim()}”`, about: 'Opens your browser', kind: 'Web', icon: 'search', idle: !out.length, run: () => { window.open(`https://duckduckgo.com/?q=${encodeURIComponent(text.trim())}`, '_blank', 'noopener'); } }];
	}

	// ---------- keys ----------
	private hint() {
		const r = this.rows[this.at], pairs: [string, string][] = this.rows.length
			? [['↑ ↓', 'choose'], ['Enter', r ? (r.kind === 'Keep in log' ? 'keep in log' : r.kind === 'Web' ? 'search the web' : r.line ? 'run' : 'open') : 'say what is wrong'], ...(this.completes() ? [['Tab', 'complete'] as [string, string]] : []), ['Esc', 'clear']]
			: this.mode === 'find' ? [['Esc', 'close']] : [...(this.before.length ? [['↑', 'last command'] as [string, string]] : []), ['help', 'everything you can type']];
		this.keys.replaceChildren(...pairs.map(([k, what]) => h('span', {}, h('kbd', {}, k), ` ${what}`)));
	}
	private completes() { const line = this.rows[this.at]?.line; return line && line !== this.input.value && !this.rows[this.at].big ? line : null; }
	private key(e: KeyboardEvent) {
		const n = this.rows.length;
		if (e.isComposing || e.ctrlKey || e.metaKey || e.altKey) return;
		if (e.key === 'ArrowDown' && n) { e.preventDefault(); this.choose((this.at + 1) % n); }
		else if (e.key === 'ArrowUp' && n && this.back < 0) { e.preventDefault(); this.choose((this.at <= 0 ? n : this.at) - 1); }
		else if (e.key === 'ArrowUp' && this.before.length) { e.preventDefault(); this.back = Math.min(this.back + 1, this.before.length - 1); this.input.value = this.before[this.back]; const b = this.back; this.look(); this.back = b; }
		else if (e.key === 'Tab' && !e.shiftKey && this.completes()) { e.preventDefault(); this.input.value = this.completes()!; this.look(); } // the next Tab goes on through the page
		else if (e.key === 'Escape' && this.input.value) { e.preventDefault(); this.clear(); }
		else if (e.key === 'Escape' && this.mode === 'demo') this.input.blur();
	}
	private enter() {
		const row = this.rows[this.at], text = this.input.value;
		if (!text.trim() || (this.mode === 'find' && !row?.href)) return;
		if (row?.href) { this.leave(); location.href = row.href; return; }
		if (row?.run) { row.run(); if (row.kind === 'Web') return; } else this.run(row?.line ?? text);
		if (!/^\s/.test(text) && this.before[0] !== text) this.before.unshift(text);
		this.back = -1; this.clear();
		const box = this.log?.parentElement; if (box) box.scrollTop = 0;
	}

	// ---------- the log ----------
	private write(line: string, tone: string, ...body: (Node | string)[]): HTMLElement {
		const entry = h('article', { className: 'entry' }, h('header', {}, h('span', { className: 'line' }, line.trim()), h('time', {}, clock())),
			...body.map(b => (typeof b === 'string' ? h('p', { className: tone }, b) : b)));
		this.log!.prepend(entry);
		return entry;
	}
	private change(name: string, to: string, apply: (v: string) => void): string {
		const from = this.config[name];
		this.config[name] = to; apply(to);
		this.undos.push(() => { this.config[name] = from; apply(from); return `${name} is ${from} again.`; });
		return from;
	}
	private apply: Record<string, (v: string) => void> = {
		theme: v => setTheme(v), glass: v => this.root.style.setProperty('--glass', v),
		'font.size': v => this.root.style.setProperty('--size', v), 'window.width': v => this.root.style.setProperty('--width', `${v}px`),
	};
	private range: Record<string, [number, number]> = { glass: [0, 1], 'font.size': [0.8, 1.5], 'window.width': [480, 1600] };

	private setting(line: string, name: string, value: string) {
		const reset = name === 'reset' && !!value;
		if (reset) [name, value] = [value, ''];
		value = value.replace(/^=\s*/, '');
		const s = this.data?.settings.find(s => s.name === name), error = (t: string) => this.write(line, 'error', t);
		if (!s) return error(`There is no setting “${name}”. “config” shows them all`);
		const now = name === 'theme' ? document.documentElement.dataset.theme! : this.config[name];
		const link = h('p', { className: 'dim' }, h('a', { href: `${to('/settings/')}#${settingId(name)}` }, 'About this setting'));
		if (reset && (name === 'theme' || this.range[name])) {
			if (now === s.value) return this.write(line, 'dim', `${name} isn't changed here. It is ${s.value}.`);
			this.config[name] = now!; this.change(name, s.value, this.apply[name]);
			return this.write(line, '', `${name} is ${s.value} again.`, h('p', { className: 'dim' }, '“undo” brings back what it was.'));
		}
		if (!value && !reset) return this.write(line, 'dim', h('p', {}, `${name} is ${now ?? s.value}`), `${s.label ? `${s.label}. ` : ''}${s.about}`, link);
		if (name === 'theme') return this.theme(line, value);
		const range = this.range[name];
		if (!range) return this.write(line, 'dim', `The demo can't show “${name}”. In the launcher this changes it at once, and “undo” takes it back.`, link);
		const n = Number(value);
		if (!(n >= range[0] && n <= range[1])) return error(`“${name}” must be a number from ${range[0]} to ${range[1]}, not ${value}`);
		const from = this.change(name, String(n), this.apply[name]);
		return this.write(line, '', `${name} is ${n} now, instead of ${from}. “undo” takes it back.`);
	}
	private theme(line: string, name: string) {
		const fits = this.data!.themes.some(t => [t, `${t}-light`, `${t}-auto`].includes(name));
		if (!fits && /^wallpaper(-light|-auto)?$/.test(name)) return this.write(line, 'dim', 'In the launcher this takes the colours from the wallpaper. The demo can\'t do that.');
		if (!fits) return this.write(line, 'error', this.data!.says.theme.replace(`${BIN}: `, '').replace('nope', name));
		this.config.theme = document.documentElement.dataset.theme!;
		this.change('theme', name, this.apply.theme);
		return this.write(line, '', `Theme is now ${name}.`);
	}
	private rowsOf(commands: Command[]) {
		return h('ul', { className: 'found' }, ...commands.map(c => h('li', {}, h('a', { href: `${to('/commands/')}#${commandId(c.name)}` }, c.usage), ' ', h('span', { className: 'dim' }, c.about))));
	}
	private timer(line: string, rest: string) {
		let total = 0, name = rest, m; // “1h30m tea”, “1 h 30 min”
		while ((m = /^(\d{1,5})\s*(h|hours?|m|min|minutes?|s|sec|seconds?)(?=[\d\s]|$)\s*/i.exec(name))) { total += +m[1] * ({ h: 3600, m: 60, s: 1 } as Record<string, number>)[m[2][0].toLowerCase()]; name = name.slice(m[0].length); }
		const length = [[Math.floor(total / 3600), 'h'], [Math.floor(total / 60) % 60, 'min'], [total % 60, 's']].filter(([n]) => n).map(p => p.join(' ')).join(' ');
		if (!total || total > 86400) return this.write(line, 'dim', 'The demo takes a length such as 10s, 5m or 1h30m: timer 10s tea');
		if (this.timers >= 5) return this.write(line, 'dim', 'Five timers are enough for a demo.');
		this.timers++;
		const title = name ? name[0].toUpperCase() + name.slice(1) : `${length} timer`, began = new Date(), due = +began + total * 1000;
		const left = h('p', { className: 'big' }), entry = this.write(line, 'dim', left, `${title}, until ${clock(new Date(due))}`);
		left.setAttribute('role', 'timer');
		const pad = (n: number) => String(n).padStart(2, '0');
		const tick = () => {
			const s = Math.ceil((due - Date.now()) / 1000);
			if (s > 0) { left.textContent = `${s >= 3600 ? `${Math.floor(s / 3600)}:${pad(Math.floor(s / 60) % 60)}` : Math.floor(s / 60)}:${pad(s % 60)}`; setTimeout(tick, 250); return; }
			this.timers--;
			entry.lastElementChild!.textContent = `${length} from ${clock(began)}, over at ${clock(new Date(due))}`;
			left.replaceWith(h('p', { className: 'good' }, `${title}: time is up`));
		};
		tick();
	}

	private run(input: string) {
		const line = input.trim(), [word, ...more] = line.split(/\s+/), rest = more.join(' '), d = this.data;
		const unit = convert(line), s = unit ? null : sum(line.replace(/^calc /, '')), date = day(line), fixed = d?.fixed[line.toLowerCase()];
		if (fixed) return void this.write(line, '', h('p', { className: 'big' }, fixed));
		if (unit) return void this.write(line, '', h('p', { className: 'big' }, unit.value));
		if (s) return void ('value' in s ? this.write(line, '', h('p', { className: 'big' }, s.value)) : this.write(line, 'error', s.error));
		if (date) return void this.write(line, 'dim', h('p', { className: 'big' }, date.value), date.about);
		if (!d) return void this.write(line, 'error', 'The rest of the demo couldn\'t be loaded. Sums and dates still work.');
		const commands = d.groups.flatMap(g => g.commands), c = commands.find(c => c.name === (word.startsWith('$') ? '$' : word)), all = h('a', { href: to('/commands/') }, 'All commands');
		if (!c) {
			const meant = commands.find(c => c.name === word.toLowerCase()), unknown = d.says.unknown.replace(`${BIN}: `, '').replace('xyzzy', line);
			if (meant) return void this.write(line, 'error', `${unknown}. Did you mean “${meant.name}”?`);
			// One word is as unknown to the launcher. A longer line may be a date, a unit or a sum that only this demo doesn't know.
			return void (/^[\p{L}-]+$/u.test(line) ? this.write(line, 'error', unknown) : this.write(line, 'dim', h('p', {}, line.startsWith('/') ? 'In the launcher this searches the log. The demo doesn\'t do that. ' : 'The demo doesn\'t know this line. The launcher may, as it knows more sums, units and dates. ', all)));
		}
		if (chained(line)) return void this.write(line, 'dim', 'The demo runs one command at a time. In the launcher:', h('p', {}, d.chaining));
		const search = d.settings.find(s => s.name === `searches.${c.name}`)?.value ?? (c.name === 'web' ? 'https://duckduckgo.com/?q=%s' : null);
		if (search) {
			if (!rest) return void this.write(line, 'error', `Say what to search for: ${c.name} rust traits`);
			window.open(search.replace('%s', encodeURIComponent(rest)), '_blank', 'noopener');
			return void this.write(line, 'dim', 'Opened in your browser.');
		}
		switch (c.name) {
			case 'clear': this.log!.replaceChildren(); return;
			case 'calc': return void this.write(line, rest ? 'dim' : 'error', rest ? 'The demo can\'t work this out. The launcher knows more, such as sqrt(2) and pi.' : 'Write a sum, for example: calc 18 * 1.21');
			case 'time': if (!rest) return void this.write(line, 'dim', h('p', { className: 'big' }, clock()), day('date')!.value); break;
			case 'echo': return void this.write(line, '', rest);
			case 'help': {
				if (!rest) return void this.write(line, 'dim', ...d.groups.flatMap(g => [h('h3', {}, g.title), this.rowsOf(g.commands)]));
				const one = commands.find(c => c.name === rest.toLowerCase()), found = find(commands, rest);
				if (one) return void this.write(line, 'dim', h('p', { className: 'mono' }, one.usage), one.about, ...one.more);
				return void (found.length ? this.write(line, 'dim', 'These do something like it:', this.rowsOf(found)) : this.write(line, 'dim', `The demo knows no command for “${rest}”.`));
			}
			case 'theme': return void (rest ? this.theme(line, rest.toLowerCase()) : this.write(line, 'dim', `${d.themes.join(', ')}. With “-light” behind it a theme is light, and with “-auto” like your computer.`));
			case 'config': if (rest === 'reset') return void this.write(line, 'error', d.says.reset.replace(`${BIN}: `, ''));
				return void (rest ? this.setting(line, more[0].split('=')[0], rest.replace(/^[^\s=]+/, '').trim()) : this.write(line, 'dim', h('p', {}, h('a', { href: to('/settings/') }, `All ${d.settings.length} settings`), ' are on a page of this site.')));
			case 'font': if (more[0] === 'size' && more[1]) return void this.setting(line, 'font.size', more[1]); break;
			case 'undo': { const last = this.undos.pop(); return void this.write(line, last ? '' : 'dim', last ? last() : 'Nothing has been changed since this page was opened. “theme gruvbox-auto” brings back the first colours.'); }
			case 'wallpaper': {
				if (!rest) return void this.write(line, 'dim', h('p', {}, 'In the launcher this opens the gallery. Here it is ', h('a', { href: to('/wallpapers/') }, 'a page of its own'), '.'));
				const id = more[0].toLowerCase(), w = d.wallpapers.find(w => w.id === id || w.title.toLowerCase() === rest.toLowerCase());
				if (!w && id !== 'off') return void this.write(line, 'error', d.says.wallpaper.replace(`${BIN}: `, '').replace('nope', rest));
				const params: Record<string, number> = {};
				if (w) for (const [k, v = ''] of more.filter(p => p.includes('=')).map(p => p.split('='))) {
					const p = w.params.find(p => p.id === k);
					if (!p) return void this.write(line, 'error', `This shader has no setting “${k}”${w.params.length ? `, it has ${w.params.map(p => p.id).join(', ')}` : ''}`);
					if (!v || !(+v >= p.min && +v <= p.max)) return void this.write(line, 'error', `“${k}” is a number from ${p.min} to ${p.max}, not “${v}”`);
					params[k] = +v;
				}
				this.desk?.wallpaper(w?.id ?? null, params);
				return void this.write(line, '');
			}
			case 'timer': if (rest && more[0] !== 'stop') return void this.timer(line, rest); break;
			case 'status': return void this.write(line, 'dim', d.says.status);
			case 'reminders': if (!rest) return void this.write(line, 'dim', d.says.reminders); break;
			case 'plugin': return void this.write(line, 'dim', h('p', {}, 'The demo has no plugins. ', h('a', { href: to('/plugins/') }, 'What there is, and what they may do'), '.'));
			case 'settings': return void this.write(line, 'dim', h('p', {}, h('a', { href: to('/settings/') }, 'All settings'), ' are on a page of this site.'));
		}
		this.write(line, 'dim', c.name === '$' ? 'A web page has no shell. In the launcher the command runs, and its output goes into the log.' : 'The demo doesn\'t do this. In the launcher:', h('p', {}, h('a', { href: `${to('/commands/')}#${commandId(c.name)}` }, c.usage), ' ', c.about));
	}
}
