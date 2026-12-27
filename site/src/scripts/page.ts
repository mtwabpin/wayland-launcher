// What every page has: copying code, filters, and typing that opens the prompt.
import { Prompt } from './prompt';
import { store } from './theme';

const dialog = document.querySelector<HTMLDialogElement>('#find')!;
const finder = new Prompt(dialog.querySelector('.panel')!, 'find', () => dialog.close());
const heroRoot = document.querySelector<HTMLElement>('.hero .panel');
export const hero = heroRoot && new Prompt(heroRoot, 'demo');

// On a phone the names of the pages don't all fit: show the one that is open.
const strip = document.querySelector<HTMLElement>('.top nav')!, here = strip.querySelector<HTMLElement>('[aria-current]');
if (here) strip.scrollLeft = here.offsetLeft - (strip.clientWidth - here.offsetWidth) / 2;

const inView = (el: HTMLElement) => { const b = el.getBoundingClientRect(); return b.top >= 0 && b.top < innerHeight - 60; };
function open() {
	if (hero && inView(hero.input)) hero.input.focus({ preventScroll: true });
	else { finder.clear(); dialog.showModal(); finder.input.focus(); }
}
document.querySelectorAll('[data-find]').forEach(b => b.addEventListener('click', () => { finder.clear(); dialog.showModal(); finder.input.focus(); }));
dialog.addEventListener('click', e => { if (e.target === dialog) dialog.close(); });

// A letter opens the prompt, as in the launcher. Everything that scrolls or moves the focus stays with the browser. It can be switched off
// at the end of the page, for those who steer with single keys or their voice. Ctrl+K always works.
let typing = store.get('typing') !== 'off';
const toggle = document.querySelector<HTMLButtonElement>('#typing')!;
const tell = () => { toggle.setAttribute('aria-pressed', String(typing)); toggle.querySelector('b')!.textContent = typing ? 'on' : 'off'; };
toggle.addEventListener('click', () => { typing = !typing; store.set('typing', typing ? 'on' : 'off'); tell(); });
tell();
addEventListener('keydown', e => {
	if (e.defaultPrevented || e.isComposing || dialog.open) return;
	if (e.key.toLowerCase() === 'k' && (e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey) { e.preventDefault(); open(); return; }
	if (!typing || e.ctrlKey || e.metaKey || e.altKey || (e.target as HTMLElement).closest('input,textarea,select,[contenteditable]')) return;
	if (e.key === '/') { e.preventDefault(); open(); }
	else if (/^[\p{L}\p{N}$]$/u.test(e.key)) open(); // the letter itself then lands in the prompt
});

// ---------- code ----------
document.querySelectorAll<HTMLElement>('pre').forEach(pre => {
	const button = document.createElement('button');
	button.type = 'button'; button.className = 'copy'; button.textContent = 'Copy';
	button.addEventListener('click', async () => {
		try { await navigator.clipboard.writeText(pre.innerText.trimEnd()); button.textContent = 'Copied'; }
		catch { getSelection()?.selectAllChildren(pre); button.textContent = 'Press Ctrl+C'; }
		setTimeout(() => { button.textContent = 'Copy'; }, 2000);
	});
	const frame = document.createElement('div'); frame.className = 'code';
	pre.replaceWith(frame); frame.append(pre, button);
	if (pre.scrollWidth > pre.clientWidth) pre.tabIndex = 0; else pre.removeAttribute('tabindex');
});

// ---------- lists with a filter ----------
document.querySelectorAll<HTMLInputElement>('input[data-filter]').forEach(input => {
	const list = document.querySelector<HTMLElement>(input.dataset.filter!)!, count = document.querySelector<HTMLElement>(`#${input.id}-count`)!;
	const rows = [...list.querySelectorAll<HTMLElement>('[data-words]')], all = count.textContent!;
	const show = () => {
		const words = input.value.toLowerCase().split(/\s+/).filter(Boolean);
		let n = 0;
		for (const row of rows) { row.hidden = !words.every(w => row.dataset.words!.includes(w)); n += +!row.hidden; }
		list.querySelectorAll<HTMLElement>('[data-group]').forEach(g => { g.hidden = !g.querySelector('[data-words]:not([hidden])'); });
		count.textContent = words.length ? (n ? `${n} of ${rows.length}` : 'Nothing fits. Try another word') : all;
	};
	input.addEventListener('input', show);
	input.addEventListener('keydown', e => { if (e.key === 'Escape' && input.value) { e.preventDefault(); input.value = ''; show(); } });
	// A link to a row must find it, also after a search.
	addEventListener('hashchange', () => { if (input.value && document.getElementById(location.hash.slice(1))?.closest('[hidden]')) { input.value = ''; show(); document.getElementById(location.hash.slice(1))?.scrollIntoView(); } });
	if (input.value) show();
});
