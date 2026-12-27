// The first screen: the wallpaper behind the prompt, and the examples beside it.
import { hero } from './page';
import { Wallpaper } from './shader';

const root = document.querySelector<HTMLElement>('.hero')!, canvas = root.querySelector('canvas')!, posters = root.querySelector<HTMLElement>('.posters')!;
const name = root.querySelector<HTMLElement>('#wall-name')!, pause = root.querySelector<HTMLButtonElement>('#wall-pause')!;
const wall = new Wallpaper(canvas);
const titles: Record<string, string> = JSON.parse(root.dataset.wallpapers!);
wall.onchange = () => { pause.hidden = !wall.animated; pause.textContent = wall.moving ? 'Pause' : 'Play'; };
pause.addEventListener('click', () => wall.pause(wall.moving));

async function show(id: string | null, params: Record<string, number> = {}) {
	posters.hidden = id !== 'koi'; // the picture is of this one only
	name.textContent = id ? titles[id] : 'No wallpaper';
	if (!id) { wall.off(); return; }
	if (!(await wall.show(id, { params: { ...defaults[id], ...params } })) && id !== 'koi') name.textContent = `${titles[id]} can't be drawn in this browser`;
}
const defaults: Record<string, Record<string, number>> = JSON.parse(root.dataset.params!);

// The panel may grow and shrink without moving the page below it.
const settle = () => { root.style.minHeight = ''; root.style.minHeight = `${root.offsetHeight}px`; };
settle();
let width = innerWidth;
addEventListener('resize', () => { if (innerWidth !== width) { width = innerWidth; settle(); } });

hero!.desk = { wallpaper: (id, params) => void show(id, params) };
root.querySelectorAll<HTMLButtonElement>('[data-type]').forEach(b => b.addEventListener('click', () => { root.classList.add('used'); void hero!.type(b.dataset.type!, b.dataset.run !== undefined); }));
hero!.input.addEventListener('input', () => root.classList.add('used'));

// First the page, then the wallpaper: nobody waits for it.
const start = () => void show('koi');
'requestIdleCallback' in window ? requestIdleCallback(start, { timeout: 2000 }) : setTimeout(start, 300);
