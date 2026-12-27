// What the demo works out by itself, as the launcher does it. `pnpm check` compares it with recorded answers of the real program.

// ---------- numbers: exact fractions as long as they are small, then floating point (crates/tools/src/number.rs) ----------
type Num = { up: bigint; low: bigint } | number;
const LARGEST = 1n << 127n;
const abs = (n: bigint) => (n < 0n ? -n : n);
const common = (a: bigint, b: bigint): bigint => { a = abs(a); b = abs(b); while (b) [a, b] = [b, a % b]; return a; };
function fraction(up: bigint, low: bigint): Num {
	if (low < 0n) [up, low] = [-up, -low];
	const c = common(up, low) || 1n;
	up /= c; low /= c;
	return abs(up) < LARGEST && low < LARGEST ? { up, low } : Number(up) / Number(low);
}
const float = (n: Num) => (typeof n === 'number' ? n : Number(n.up) / Number(n.low));
const both = (a: Num, b: Num, exact: (a: { up: bigint; low: bigint }, b: { up: bigint; low: bigint }) => Num, rough: (a: number, b: number) => number): Num =>
	typeof a === 'object' && typeof b === 'object' ? exact(a, b) : rough(float(a), float(b));
const add = (a: Num, b: Num) => both(a, b, (a, b) => fraction(a.up * b.low + b.up * a.low, a.low * b.low), (a, b) => a + b);
const mul = (a: Num, b: Num) => both(a, b, (a, b) => fraction(a.up * b.up, a.low * b.low), (a, b) => a * b);
const neg = (a: Num): Num => (typeof a === 'number' ? -a : { up: -a.up, low: a.low });
const zero = (a: Num) => float(a) === 0;
const div = (a: Num, b: Num) => { if (zero(b)) throw 'Nothing can be divided by 0'; return both(a, b, (a, b) => fraction(a.up * b.low, a.low * b.up), (a, b) => a / b); };
function pow(a: Num, b: Num): Num {
	if (typeof a === 'object' && typeof b === 'object' && b.low === 1n && abs(b.up) < 500n) {
		if (b.up < 0n && a.up === 0n) throw 'Nothing can be divided by 0';
		return b.up < 0n ? fraction(a.low ** -b.up, a.up ** -b.up) : fraction(a.up ** b.up, a.low ** b.up);
	}
	return float(a) ** float(b);
}
function mod(a: Num, b: Num): Num {
	if (zero(b)) throw 'Nothing can be divided by 0';
	const [x, y] = [float(a), float(b)], rest = x - y * Math.floor(x / y);
	return Number.isSafeInteger(rest) ? fraction(BigInt(rest), 1n) : rest;
}
/** “1,000” and “1 000” are a thousand, “1,5” is one and a half, and “1,2,3” is no number (crates/tools/src/calc.rs). */
const NUMBER = String.raw`\d+(?: \d{3}(?!\d))*(?:,\d+)*(?:\.\d*)?|\.\d+`;
function parse(digits: string): Num {
	let [whole, part = ''] = digits.replaceAll(' ', '').split('.');
	const groups = whole.split(','), last = groups.at(-1)!;
	const thousands = groups.length > 1 && /^\d{1,3}$/.test(groups[0]) && groups[0] !== '0' && last.length === 3 && groups.slice(1, -1).every(g => g.length === 2 || g.length === 3);
	if (groups.length === 2 && !thousands && !digits.includes('.')) [whole, part] = groups;
	else if (groups.length > 1 && !thousands) throw null;
	else whole = groups.join('');
	return fraction(BigInt((whole || '0') + part), 10n ** BigInt(part.length));
}

const trim = (d: string) => (d.includes('.') ? d.replace(/0+$/, '').replace(/\.$/, '') : d);
/** All digits of a fraction, if there are at most 20 after the point. */
function decimal(n: { up: bigint; low: bigint }): string | null {
	for (let places = 0n, scale = 1n; places <= 20n; places++, scale *= 10n) {
		if (n.up * scale % n.low) continue;
		const digits = abs(n.up * scale / n.low).toString().padStart(Number(places) + 1, '0'), at = digits.length - Number(places);
		return (n.up < 0n ? '-' : '') + digits.slice(0, at) + (places ? '.' + digits.slice(at) : '');
	}
	return null;
}
function text(n: Num): [string, boolean] {
	const exact = typeof n === 'object' && decimal(n);
	if (exact) return [exact, false];
	const f = float(n);
	if (!Number.isFinite(f)) throw 'That is too large';
	if (f === 0) return ['0', false];
	const size = Math.floor(Math.log10(Math.abs(f)));
	if (size < -9 || size >= 21) { const [d, e] = f.toExponential(10).split('e'); return [`${trim(d)}e${e.replace('+', '')}`, true]; }
	return [trim(f.toFixed(size < 0 ? 9 - size : Math.min(10, Math.max(0, 14 - size)))), true];
}
/** For measurements: a long number is cut to 8 digits. */
function short(n: Num): string {
	const [long, rounded] = text(n);
	if (long.includes('e') || !long.includes('.') || (long.replace(/^[-0.]+/, '').replace(/\D/g, '').length <= 11 && !rounded)) return long;
	const f = float(n);
	return trim(f.toFixed(Math.max(0, 7 - Math.floor(Math.log10(Math.abs(f))))));
}
const grouped = (d: string) => d.replace(/^(-?)(\d+)/, (_, sign, whole) => sign + whole.replace(/\B(?=(\d{3})+$)/g, ','));

// ---------- sums ----------
/** The answer of a line that is a sum, the error of one without an answer, or null. */
export function sum(line: string): { value: string } | { error: string } | null {
	const source = line.trim().replace(/^=|=$/g, '').toLowerCase().replaceAll('**', '^').replace(/(\d)\s*x\s*(?=[\d(.])/g, '$1*').replace(/[×·]/g, '*').replaceAll('÷', '/').replace(/[−–]/g, '-');
	if (!source || line.length > 200 || /^\d{4}-\d\d?-\d\d?$|^\d\d?\/\d\d?\/\d{4}$/.test(source.trim())) return null;
	const tokens = source.match(new RegExp(`${NUMBER}|of\\b|mod\\b|[-+*/^%()]|\\S`, 'g')) ?? [];
	if (tokens.some(t => !/^(\.?\d.*|of|mod|[-+*/^%()])$/.test(t)) || !tokens.some(t => /^(of|mod|[-+*/^%])$/.test(t)) || !/\d/.test(source)) return null;
	let at = 0;
	const next = () => tokens[at], starts = (t?: string) => !!t && /^[\d.(]/.test(t), stop = () => { throw null; };
	// A percentage is remembered as one, because “100 + 5%” adds 5 % of what stands before it.
	type Value = { n: Num; percent?: boolean };
	const plain = (v: Value): Num => (v.percent ? div(v.n, fraction(100n, 1n)) : v.n);
	const first = (): Value => {
		const t = next();
		if (t === '(') { at++; const v = sums(); if (next() !== ')') stop(); at++; return { n: v }; }
		if (!t || !/^[\d.]/.test(t)) stop();
		at++;
		return { n: parse(t!) };
	};
	const power = (): Value => { // -2^2 is -4, and 2^3^2 is 2^9
		if (next() === '-') { at++; const v = power(); return { ...v, n: neg(v.n) }; }
		if (next() === '+') { at++; return power(); }
		let v = first();
		if (next() === '^') { at++; v = { n: pow(v.n, plain(power())) }; }
		if (next() === '%' && !starts(tokens[at + 1])) { at++; v = { n: v.n, percent: true }; }
		return v;
	};
	const products = (): Value => {
		let v = power();
		for (;;) {
			const t = next();
			if (t === '*') { at++; v = { n: mul(plain(v), plain(power())) }; }
			else if (t === '/') { at++; v = { n: div(plain(v), plain(power())) }; }
			else if (t === '%' || t === 'mod') { at++; v = { n: mod(plain(v), plain(power())) }; }
			else if (t === 'of' && v.percent) { at++; v = { n: mul(plain(v), plain(power())) }; }
			else return v;
		}
	};
	const sums = (): Num => {
		let total = plain(products());
		while (next() === '+' || next() === '-') {
			const minus = tokens[at++] === '-', v = products();
			const n = v.percent ? mul(total, plain(v)) : v.n;
			total = add(total, minus ? neg(n) : n);
		}
		return total;
	};
	try {
		const n = sums();
		return at === tokens.length ? { value: grouped(text(n)[0]) } : null;
	} catch (e) {
		if (typeof e === 'string') return { error: e };
		if (e === null) return null;
		throw e;
	}
}

// ---------- units: the common ones of crates/tools/src/units.rs ----------
const KINDS: [string, Record<string, string>][] = [
	['Length', { 'm|metre|meter': '1', 'km|kilometre|kilometer': '1000', 'cm|centimetre|centimeter': '0.01', 'mm|millimetre|millimeter': '0.001', 'mi|mile': '1609.344', 'yd|yard': '0.9144', 'ft|foot|feet|\'': '0.3048', 'in|inch|inches|"': '0.0254' }],
	['Mass', { 'g|gram': '1', 'kg|kilo|kilogram': '1000', 'mg|milligram': '0.001', 'lb|lbs|pound': '453.59237', 'oz|ounce': '28.349523125', 'st|stone': '6350.29318' }],
	['Time', { 's|sec|second': '1', 'min|minute': '60', 'h|hr|hour': '3600', 'd|day': '86400', 'wk|week': '604800' }],
	['Temperature', { '°C|c|celsius': '1', '°F|f|fahrenheit': '5/9', 'K|kelvin': '1' }],
];
const ZERO: Record<string, Num> = { '°C': fraction(27315n, 100n), '°F': fraction(45967n, 180n) };
function unit(name: string) {
	const low = name.toLowerCase(), single = low.length > 3 && low.endsWith('s') ? low.slice(0, -1) : low;
	for (const [kind, units] of KINDS) for (const [names, size] of Object.entries(units)) {
		const all = names.split('|');
		if (all.some(n => n.toLowerCase() === low || n === single)) { const [a, b] = size.split('/'); return { kind, name: all[0], size: b ? div(parse(a), parse(b)) : parse(a) }; }
	}
	return null;
}
/** “5 ft 3 in to cm” */
export function convert(line: string): { value: string; kind: string } | null {
	const m = /^(.+?)\s+(?:to|in|as)\s+([a-z°'"]+)$/i.exec(line.trim().replace(/^convert\s+/i, '')), target = m && unit(m[2]);
	if (!m || !target) return null;
	const parts = [...m[1].matchAll(new RegExp(`(-?(?:${NUMBER}))\\s*([a-z°'"]+)\\s*`, 'gi'))];
	if (!parts.length || parts.map(p => p[0]).join('') !== m[1]) return null;
	let total: Num = fraction(0n, 1n), before = Infinity;
	for (const [, digits, name] of parts) {
		const u = unit(name);
		if (!u || u.kind !== target.kind || float(u.size) >= before || (u.kind === 'Temperature' && parts.length > 1)) return null;
		before = float(u.size);
		let n: Num;
		try { n = digits.startsWith('-') ? neg(parse(digits.slice(1))) : parse(digits); } catch { return null; }
		total = add(total, add(mul(n, u.size), ZERO[u.name] ?? fraction(0n, 1n)));
	}
	const value = div(add(total, neg(ZERO[target.name] ?? fraction(0n, 1n))), target.size);
	return { value: `${grouped(short(value))} ${target.name}`, kind: target.kind };
}

// ---------- dates ----------
const DAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
function week(d: Date): number { // ISO: the week belongs to the year of its Thursday
	const thursday = new Date(Date.UTC(d.getFullYear(), d.getMonth(), d.getDate() + 4 - (d.getDay() || 7)));
	return Math.ceil(((+thursday - Date.UTC(thursday.getUTCFullYear(), 0, 1)) / 864e5 + 1) / 7);
}
/** “next friday”, “in 3 weeks”, “today + 10 days”, “date tomorrow” */
export function day(line: string, now = new Date()): { value: string; about: string } | null {
	const asked = line.trim().toLowerCase(), words = asked.replace(/^date /, ''), later = (n: number) => new Date(now.getFullYear(), now.getMonth(), now.getDate() + n);
	let days: number | null = words === 'date' ? 0 : null, m;
	if (words !== asked) days = ['yesterday', 'today', 'tomorrow'].indexOf(words) - 1;
	if (days === -2) days = null;
	if ((m = /^(?:in|today ([+-])) (\d{1,4}) (day|week)s?$/.exec(words))) days = +m[2] * (m[3] === 'week' ? 7 : 1) * (m[1] === '-' ? -1 : 1);
	if ((m = /^in (\d{1,2}) months?$/.exec(words))) { // the 31st becomes the last day of a shorter month
		const last = new Date(now.getFullYear(), now.getMonth() + +m[1] + 1, 0), then = new Date(last.getFullYear(), last.getMonth(), Math.min(now.getDate(), last.getDate()));
		days = Math.round((+then - +later(0)) / 864e5);
	}
	if ((m = /^next ([a-z]{3,9})$/.exec(words))) {
		const name = m[1], wanted = DAYS.findIndex(d => d.toLowerCase() === name || d.slice(0, 3).toLowerCase() === name);
		if (wanted >= 0) days = 7 - (now.getDay() + 6) % 7 + (wanted + 6) % 7; // in the week that begins next Monday
	}
	if (days === null) return null;
	const d = later(days), far = ({ '-1': 'yesterday', 0: 'today', 1: 'tomorrow' } as Record<number, string>)[days] ?? (days < 0 ? `${-days} days ago` : `in ${days} days`);
	return { value: `${DAYS[d.getDay()]} ${d.getDate()} ${MONTHS[d.getMonth()]} ${d.getFullYear()}`, about: `${far}, week ${week(d)}` };
}

// ---------- “help louder”: crates/core/src/commands/help.rs, without its guesses at typing mistakes ----------
export type Command = { name: string; usage: string; about: string; words: string; more: string[] };
const SMALL = new Set('a an the to my me i do does how what is it of for in on off and or with turn set show get make see use can all command something computer'.split(' '));
const split = (t: string) => t.toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(Boolean);
function score(c: Command, typed: string): number {
	const word = typed.length > 4 && !typed.endsWith('ss') ? typed.replace(/s$/, '') : typed, long = word.length > 2;
	const starts = (t: string) => long && split(t).some(w => w.startsWith(word));
	if (c.name === word) return 10;
	if (split(c.words).includes(word)) return 8;
	if (starts(c.name)) return 7;
	if (starts(c.about) || split(c.about).includes(word)) return 5;
	return starts(c.words) || starts(c.usage) ? 4 : 0;
}
export function find(all: Command[], asked: string, most = 8): Command[] {
	let words = [...new Set(split(asked))].filter(w => !SMALL.has(w));
	if (!words.length) words = split(asked);
	const found = all.map(c => { const s = words.map(w => score(c, w)).filter(Boolean); return { c, fits: s.length, sum: s.reduce((a, b) => a + b, 0) }; });
	const best = Math.max(0, ...found.map(f => f.fits));
	return found.filter(f => best && f.fits === best).sort((a, b) => b.sum - a.sum || (a.c.name < b.c.name ? -1 : 1)).slice(0, most).map(f => f.c);
}
