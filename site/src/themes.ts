import themes from './data/themes.json';

type Theme = Record<string, string>;
const all = themes as Record<string, Theme>;
export const names = Object.keys(all).filter(n => !n.endsWith('-light'));

// Small text on a page needs more contrast than some themes give it in a window. Where it is too little, the colour goes a few steps towards that
// of the text, until it can be read on the page and on the background of code.
const parts = (hex: string) => [1, 3, 5].map(i => parseInt(hex.slice(i, i + 2), 16));
const mix = (a: number[], b: number[], share: number) => a.map((x, i) => x * share + b[i] * (1 - share));
const light = (c: number[]) => { const [r, g, b] = c.map(x => ((x /= 255) <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4)); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
const contrast = (a: number[], b: number[]) => { const [x, y] = [light(a), light(b)].sort((a, b) => b - a); return (x + 0.05) / (y + 0.05); };
function readable(t: Theme): Theme {
	const [bg, fg, surface] = [t.bg, t.fg, t.surface].map(parts), behind = [bg, mix(surface, bg, 0.28)], out = { ...t };
	for (const role of ['dim', 'accent', 'good', 'warn', 'error', 'info']) {
		let colour = parts(t[role]);
		for (let i = 0; i < 40 && behind.some(b => contrast(colour, b) < 4.6); i++) colour = mix(colour, fg, 0.96);
		out[role] = '#' + colour.map(x => Math.round(x).toString(16).padStart(2, '0')).join('');
	}
	return out;
}

const block = (t: Theme, light: boolean) =>
	`color-scheme:${light ? 'light' : 'dark'};--light:${+light};--on-dark:${light ? 'none' : 'block'};--on-light:${light ? 'block' : 'none'};` + Object.entries(readable(t)).map(([role, colour]) => `--${role}:${colour}`).join(';');
/** The launcher's own themes, as it names them: “nord”, “nord-light”, and “nord-auto” for the one that fits the desktop. */
export const css = names.map(n =>
	`[data-theme=${n}],[data-theme=${n}-auto]{${block(all[n], false)}}[data-theme=${n}-light]{${block(all[`${n}-light`], true)}}@media(prefers-color-scheme:light){[data-theme=${n}-auto]{${block(all[`${n}-light`], true)}}}`).join('');
