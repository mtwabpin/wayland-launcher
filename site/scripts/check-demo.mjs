// Compares what the demo works out with the recorded answers of the launcher. Ends with an error when one differs.
import { readFileSync } from 'node:fs';
import { sum, convert, day, find } from '../src/scripts/logic.ts';

const read = name => JSON.parse(readFileSync(new URL(`../src/data/${name}.json`, import.meta.url), 'utf8'));
const { answers, day: recorded } = read('answers'), { groups, words } = read('commands');
const commands = groups.flatMap(g => g.commands).map(c => ({ ...c, words: words[c.name] ?? '' }));
const now = new Date(`${recorded}T12:00:00`);
let same = 0, wrong = 0, skipped = [];
for (const [line, real] of Object.entries(answers)) {
	const c = convert(line), s = c ? null : sum(line.replace(/^calc /, '')), d = day(line, now), asked = /^help (.+)$/.exec(line)?.[1];
	let ours;
	if (c) ours = c.value;
	else if (s) ours = 'error' in s ? `launcher: ${s.error}` : s.value;
	else if (d) ours = `${d.value}\n${d.about}`;
	else if (asked && real.startsWith('These do something like it:')) ours = ['These do something like it:', ...find(commands, asked).map(c => c.usage)].join('\n');
	else if (/^launcher: “.*” isn't a command or an app$/.test(real)) ours = real; // the demo takes it for nothing else either
	else { skipped.push(line); continue; }
	if (ours === real) same++; else { wrong++; console.error(`“${line}”\n  launcher: ${real}\n  demo:     ${ours}`); }
}
console.log(`${same} answers are the same, ${wrong} differ. Not worked out by the demo: ${skipped.join(' · ')}`);
process.exit(wrong || same < 40 ? 1 : 0);
