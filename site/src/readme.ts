import { readFileSync } from 'node:fs';

/** The code in the README of the repository, so that both always say the same. */
const readme = readFileSync(`${process.cwd()}/../README.md`, 'utf8');
export function block(contains: string): string {
	const found = [...readme.matchAll(/^```\w*\n([\s\S]*?)^```$/gm)].map(m => m[1].trimEnd()).filter(code => code.includes(contains));
	if (found.length !== 1) throw new Error(`The README has ${found.length} blocks of code with “${contains}”, not one`);
	return found[0];
}
