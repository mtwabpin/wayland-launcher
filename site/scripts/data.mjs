// Makes src/data/*.json from what record.sh got from the launcher, and from the files of the repository that the launcher is built from.
import { readFileSync, readdirSync, writeFileSync, existsSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url)), repo = join(here, '../..'), recorded = join(here, '../.recorded');
const read = path => readFileSync(join(repo, path), 'utf8');
const hex = line => Buffer.from(line).toString('hex');
const answer = (part, line) => readFileSync(join(recorded, part, `${hex(line)}.txt`), 'utf8').trimEnd();
const raw = (part, name) => readFileSync(join(recorded, part, name), 'utf8').trimEnd();
const must = (fits, what) => { if (!fits) throw new Error(`The launcher answers differently than this script expects: ${what}`); };
const save = (name, data) => { writeFileSync(join(here, '../src/data', `${name}.json`), JSON.stringify(data, null, 1) + '\n'); return data; };

// ---------- commands: “help” and “help <command>” ----------
const groups = [];
for (const line of raw('commands', '_all.txt').split('\n').slice(1, -1)) {
	const name = /^(\$|[a-z]+)( |$)/.exec(line)?.[1];
	if (!name) { groups.push({ title: line, commands: [] }); continue; }
	const [usage, about, ...more] = answer('commands', name).split('\n');
	must(usage === line && about, `help ${name}`);
	groups.at(-1).commands.push({ name, usage, about, more });
}
const chaining = raw('commands', '_all.txt').split('\n').at(-1);
must(chaining.startsWith('Two commands'), 'the last line of “help”');
// Other words by which “help louder” finds a command. They are in the code only.
const words = {};
const source = read('crates/core/src/commands/help.rs').split('const WORDS')[1].split('];')[0];
for (const m of source.matchAll(/\(\s*"([^"]+)",\s*"([^"]*)"\s*\)/g)) if (groups.some(g => g.commands.some(c => c.name === m[1]))) words[m[1]] = m[2];
save('commands', { groups, chaining, words });

// ---------- settings: “config” and “config <setting>”, and the parts of the page “settings” from the code ----------
const titles = { Look: 'Look', Window: 'Window', Search: 'Search', Wallpaper: 'Wallpaper', Calendar: 'Calendar', Plugins: 'Plugins', Private: 'Private', More: 'More' };
const group = Object.fromEntries([...read('crates/core/src/settings/keys.rs').matchAll(/key\("([\w.]+)", (\w+), "([^"]+)"/g)].map(m => [m[1], m[2]]));
const settings = Object.keys(titles).map(id => ({ title: titles[id], settings: [] }));
const table = raw('settings', '_all.txt').split('\n').filter(l => l.includes('\t')).slice(1);
for (const line of table) {
	const [name, value] = line.split('\t'), told = answer('settings', name).split('\n');
	if (name === 'aliases') continue; // not a setting but a command of its own: the page says so
	const search = name.startsWith('searches.');
	must(told[0].startsWith(`${name} is `), `config ${name}`);
	const [label, ...about] = search ? [''] : told[1].split(/(?<=\.) /);
	settings.find(s => s.title === titles[search ? 'Search' : group[name]]).settings.push({
		name, value, label: label.replace(/\.$/, ''), about: about.join(' '), more: told.slice(search ? 1 : 2),
	});
}
save('settings', settings);

// ---------- plugins ----------
const own = ['todo', 'notes', 'weather', 'feeds', 'currency'].map(id => {
	const lines = answer('plugins', id).split('\n'), [name, version] = lines[0].split('  ');
	must(lines[0].endsWith('asks for permission'), `plugin info ${id}`);
	const permissions = [], commands = [];
	for (const line of lines.slice(2)) {
		const p = /^(\S.*?)  not allowed  (.*)$/.exec(line);
		if (p) { const [what, why] = p[2].split(/\.? Its reason: /); permissions.push({ name: p[1], what, why }); }
		else if (line.startsWith('  ') && permissions.length) permissions.at(-1).note = line.trim();
		else if (line.startsWith(`${id} `) || line.startsWith(`${id.slice(0, -1)} `)) commands.push(line.split('  '));
	}
	return { id, name, version, about: lines[1], commands, runs: lines.find(l => l.startsWith('Runs ')) ?? null, permissions };
});
const catalogue = JSON.parse(read('crates/plugins/src/catalogue/list.json'));
const listed = line => answer('plugins', line).split('\n').filter(l => /^[a-z0-9-]+$/.test(l));
const [here80, all103] = [listed('plugin get'), listed('plugin get all')];
const kolahal = { repository: catalogue.repository, commit: catalogue.commit, runs: [], partly: [], not: [] };
for (const p of catalogue.plugins) {
	const [state, reason] = p.here === 'runs' ? ['runs'] : p.here.startsWith('no: ') ? ['not', p.here.slice(4)] : ['partly', p.here];
	must(all103.includes(p.name) && here80.includes(p.name) === (state !== 'not'), `plugin get, about ${p.name}`);
	kolahal[state].push({ name: p.name, title: p.title, about: p.about, tags: p.tags, reason });
}
must(here80.length === kolahal.runs.length + kolahal.partly.length && all103.length === catalogue.plugins.length, 'how many plugins there are');
const files = id => ({ toml: raw('plugins', `${id}/plugin.toml`), code: raw('plugins', `${id}/${id.endsWith('-js') ? 'main.js' : 'main.lua'}`) });
save('plugins', { own, kolahal, hello: { lua: files('hello'), js: files('hello-js'), says: raw('plugins', '_hello.txt').split('\n')[0] } });

// ---------- answers for the demo ----------
const lines = name => readFileSync(join(here, `${name}.txt`), 'utf8').trim().split('\n');
const answers = Object.fromEntries(lines('answers').map(l => [l, answer('answers', l)]));
lines('steps').forEach((l, i) => { answers[`${i + 1}: ${l}`] = raw('steps', `${i + 1}-${hex(l)}.txt`); });
save('answers', { launcher: raw('answers', '_version.txt'), day: raw('answers', '_day.txt'), answers });

// ---------- themes, from the code: nine pairs ----------
const roles = ['bg', 'surface', 'fg', 'dim', 'accent', 'good', 'warn', 'error', 'info'];
const code = read('crates/core/src/theme.rs').split('#[cfg(test)]')[0], constant = Object.fromEntries([...code.matchAll(/const (\w+): u32 = 0x(\w{6})/g)].map(m => [m[1], m[2]]));
const themes = {};
for (const m of code.matchAll(/theme\(\s*"([\w-]+)",\s*(true|false),\s*\[([^\]]+)\],?\s*\)/g)) {
	const colours = m[3].split(',').map(c => c.trim()).filter(Boolean).map(c => '#' + (constant[c] ?? c.slice(2)));
	must(colours.length === 9, `the theme ${m[1]}`);
	themes[m[1]] = Object.fromEntries(roles.map((r, i) => [r, colours[i]]));
}
const names = answer('answers', 'theme').split('\n').filter(l => /^[\w-]+$/.test(l) && !l.endsWith('-auto') && !l.startsWith('wallpaper'));
must(names.length === 18 && names.every(n => themes[n]) && Object.keys(themes).length === 18, 'the names of the themes');
save('themes', themes);

// ---------- wallpapers, from the header of each shader ----------
const folder = 'crates/shader/shaders';
const wallpapers = readdirSync(join(repo, folder)).filter(f => f.endsWith('.frag')).map(f => {
	const text = read(`${folder}/${f}`), tag = t => new RegExp(`^// @${t} (.*)$`, 'm').exec(text)?.[1];
	const params = [...text.matchAll(/^\/\/ @param (\w+) (-?[\d.]+)\.\.(-?[\d.]+) = (-?[\d.]+) (.*)$/gm)].map(m => ({
		id: m[1], min: +m[2], max: +m[3], value: +m[4], whole: !/\./.test(m[2] + m[4]), label: m[5].replace(/ @follow.*/, ''), follows: /@follow (\S+)/.exec(m[5])?.[1],
	})).filter(p => !(f === 'rain.frag' && p.id === 'fade')); // only with a photo
	return { id: f.slice(0, -5), title: tag('name'), about: tag('description'), author: tag('author'), licence: tag('license'), fps: +(tag('fps') ?? 0), still: +(tag('still') ?? 14),
		animated: /^\/\/ @animated/m.test(text), hour: /uniform vec4 date/.test(text), photo: /^\/\/ @needs photo/m.test(text), params, small: existsSync(join(repo, folder, 'small', f.replace('.frag', '.jpg'))) };
});
save('wallpapers', wallpapers);
console.log(`${groups.flatMap(g => g.commands).length} commands, ${settings.flatMap(s => s.settings).length} settings, ${here80.length} of ${all103.length} plugins, ${Object.keys(themes).length} themes, ${wallpapers.length} wallpapers, ${Object.keys(answers).length} answers, from ${raw('answers', '_version.txt')}`);
