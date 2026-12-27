/** What the site remembers in this browser: the theme, and whether typing opens the prompt. Nothing else, and it is sent nowhere. */
export const store = {
	get: (key: string) => { try { return localStorage.getItem(key); } catch { return null; } },
	set: (key: string, value: string) => { try { localStorage.setItem(key, value); } catch { /* a private window: it counts for this page only */ } },
};
export function setTheme(name: string) {
	document.documentElement.dataset.theme = name;
	store.set('theme', name);
	dispatchEvent(new Event('themechange'));
}
