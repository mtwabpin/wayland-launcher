// The gallery: one shader at a time, with its settings.
import { Wallpaper } from './shader';

type Param = { id: string; min: number; max: number; value: number; whole: boolean; label: string };
type Shader = { id: string; title: string; about: string; hour: boolean; params: Param[]; picture: string; source: string };
const el = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const items = [...document.querySelectorAll<HTMLElement>('[data-wallpaper]')], all = items.map(i => JSON.parse(i.dataset.wallpaper!) as Shader);
const wall = new Wallpaper(document.querySelector('.screen canvas')!), pause = el<HTMLButtonElement>('stage-pause'), poster = el<HTMLImageElement>('stage-poster');
wall.onchange = () => { pause.hidden = !wall.animated; pause.textContent = wall.moving ? 'Pause' : 'Play'; };
pause.addEventListener('click', () => wall.pause(wall.moving));

let look: { params: Record<string, number>; hour: number | null } = { params: {}, hour: null };
function slider(label: string, min: number, max: number, step: number, value: number, say: (v: number) => string, change: (v: number) => void) {
	const row = document.createElement('label'), out = document.createElement('output'), input = document.createElement('input');
	Object.assign(input, { type: 'range', min, max, step }); input.value = String(value); out.textContent = say(value);
	input.addEventListener('input', () => { out.textContent = say(+input.value); change(+input.value); wall.set(look); });
	row.append(label, out, input);
	return row;
}
async function show(w: Shader) {
	const now = new Date();
	look = { params: Object.fromEntries(w.params.map(p => [p.id, p.value])), hour: null };
	el('stage-title').textContent = w.title; el('stage-about').textContent = w.about; el<HTMLAnchorElement>('stage-source').href = w.source;
	const line = () => { el('stage-line').textContent = ['wallpaper', w.id, ...w.params.filter(p => look.params[p.id] !== p.value).map(p => `${p.id}=${look.params[p.id]}`)].join(' '); };
	line();
	const hour = (v: number) => `${Math.floor(v)}:${String(Math.round(v % 1 * 60)).padStart(2, '0')}`;
	el('stage-sliders').replaceChildren(
		...w.params.map(p => slider(p.label, p.min, p.max, p.whole ? 1 : 0.05, p.value, v => String(v), v => { look.params[p.id] = v; line(); })),
		...(w.hour ? [slider('Hour of the day, only here', 0, 23.75, 0.25, now.getHours() + Math.floor(now.getMinutes() / 15) / 4, hour, v => { look.hour = v; })] : []));
	for (const [i, item] of items.entries()) item.querySelector('a')!.toggleAttribute('aria-current', all[i] === w);
	document.querySelector('.screen canvas')!.classList.remove('drawn');
	poster.src = w.picture; pause.hidden = true; el('stage-problem').hidden = true;
	const drawn = await wall.show(w.id, look);
	if (!drawn) el('stage-problem').hidden = false;
	else if (w.hour && !wall.uses('date')) el('stage-sliders').lastElementChild?.remove();
}
// “#koi” is the shader in the large picture. The small ones have other names, so that the browser doesn't go there.
const wanted = () => all.find(w => w.id === location.hash.slice(1));
items.forEach((item, i) => item.querySelector('a')!.addEventListener('click', e => {
	e.preventDefault(); history.replaceState(null, '', `#${all[i].id}`);
	void show(all[i]); el('stage').scrollIntoView({ block: 'nearest' });
}));
addEventListener('hashchange', () => { const w = wanted(); if (w) { void show(w); el('stage').scrollIntoView({ block: 'nearest' }); } });
void show(wanted() ?? all.find(w => w.id === 'jellyfish')!);
if (wanted()) el('stage').scrollIntoView({ block: 'center' });
