/** The name stands only here. “Launcher” is a working title. `BIN` is the command, as in `launcher_core::NAME`. */
export const NAME = 'Wayland launcher';
export const BIN = 'launcher';
/** What this version of the site was checked with. */
export const VERSION = 'version 11';
export const TAG = 'drop-11';
export const ABOUT = 'A keyboard-first launcher for Wayland: one prompt for apps, sums, dates and commands, a log that keeps the answers, plugins in a sandbox and live wallpapers.';

export const REPO = 'https://github.com/mtwabpin/wayland-launcher';
export const FLAKE = 'github:mtwabpin/wayland-launcher/release';
/** A file of the repository, as it was in this version. */
export const file = (path: string) => `${REPO}/blob/${TAG}/${path}`;

const base = import.meta.env.BASE_URL.replace(/\/$/, '');
/** Every link inside the site goes through this, so that it also works below a folder. */
export const to = (path: string) => `${base}${path}`;

export const PAGES = [
	{ path: '/install/', title: 'Install', about: 'NixOS, Home Manager, or only try it' },
	{ path: '/commands/', title: 'Commands', about: 'Everything you can type, with search' },
	{ path: '/plugins/', title: 'Plugins', about: 'Five that come with it, 80 of Kolahal, and your own' },
	{ path: '/wallpapers/', title: 'Wallpapers', about: 'The shaders, drawn live' },
	{ path: '/settings/', title: 'Settings', about: 'Each one, and what it can be' },
];
export const commandId = (name: string) => `command-${name === '$' ? 'shell' : name}`;
export const settingId = (name: string) => `setting-${name.replace(/[^a-z_]/g, '-')}`;
export const pluginId = (name: string, kolahal = false) => `${kolahal ? 'kolahal' : 'plugin'}-${name}`;
