{
/* ---------- helpers ---------- */
const $ = id => document.getElementById(id), root = document.documentElement;
const esc = s => String(s).replace(/[&<>"']/g, c => '&#' + c.charCodeAt() + ';');
const still = matchMedia('(prefers-reduced-motion: reduce)'), fine = !matchMedia('(pointer: coarse)').matches;
const pad = n => String(n).padStart(2, '0'), hm = d => pad(d.getHours()) + ':' + pad(d.getMinutes());
const ICON = {
  globe: '<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c5 5 5 13 0 18M12 3c-5 5-5 13 0 18"/>', term: '<path d="M5 7l5 5-5 5M13 17h6"/>',
  folder: '<path d="M3 7a2 2 0 012-2h4l2 3h8a2 2 0 012 2v7a2 2 0 01-2 2H5a2 2 0 01-2-2z"/>', code: '<path d="M8 7l-5 5 5 5M16 7l5 5-5 5"/>',
  note: '<path d="M6 3h9l4 4v14H6zM9 11h7M9 15h7"/>', music: '<circle cx="7" cy="18" r="3"/><circle cx="17" cy="16" r="3"/><path d="M10 18V6l10-2v12"/>',
  image: '<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M4 17l5-5 4 4 3-3 4 4"/><circle cx="15" cy="9" r="1"/>', film: '<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M10 9l5 3-5 3z"/>',
  cube: '<path d="M12 3l8 4.5v9L12 21l-8-4.5v-9zM4 7.5l8 4.5 8-4.5M12 12v9"/>', chat: '<path d="M4 5h16v11H10l-5 4v-4H4z"/>',
  win: '<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M3 9h18"/>', file: '<path d="M6 3h8l4 4v14H6zM14 3v4h4"/>', sum: '<rect x="5" y="3" width="14" height="18" rx="2"/><path d="M8 7h8M8 12h.01M12 12h.01M16 12h.01M8 16h.01M12 16h.01M16 16h.01"/>',
  cmd: '<path d="M13 3L5 13h6l-1 8 8-10h-6z"/>', plug: '<path d="M9 3v5M15 3v5M6 8h12v3a6 6 0 01-12 0zM12 17v4"/>', find: '<circle cx="11" cy="11" r="6"/><path d="M16 16l5 5"/>', back: '<path d="M15 5l-7 7 7 7"/>', check: '<path d="M5 12l5 5 9-10"/>',
};
const svg = i => `<svg viewBox="0 0 24 24" aria-hidden="true">${ICON[i]}</svg>`;
const tile = (i, c) => `<span class="tile"${c ? ` style="background:${c};color:#fff"` : ''}>${svg(i)}</span>`;

/* ---------- sample data ---------- */
const APPS = [['Firefox', 'Web browser', 'globe', '#c2410c', 1], ['Terminal', 'Command line', 'term', '#3f3f46', 1], ['Files', 'Browse folders', 'folder', '#2563a8', 1], ['Code editor', 'Write programs', 'code', '#5b4bb0', 1], ['Notes', 'Write things down', 'note', '#8a6a10', 1], ['Music', 'Play songs', 'music', '#1f7a4a', 1], ['Messages', 'Chat', 'chat', '#0e7490', 1], ['Photos', 'Look at pictures', 'image', '#a8326b', 1], ['Video player', 'Watch films', 'film', '#9f2d2d'], ['Blender', '3D modelling', 'cube', '#b45309'], ['Font viewer', 'Look at fonts', 'file', '#57534e'], ['Settings', 'System settings', 'win', '#475569']]
  .map(([n, d, i, c, pin]) => ({ n, d, i, c, pin, k: 'App' }));
const FILES = ['invoice-november.pdf|Documents', 'invoice-december.pdf|Documents', 'flat-plan.png|Pictures', 'talk-outline.md|Documents', 'kitchen-measurements.ods|Documents', 'fireworks.mp4|Videos', 'PLAN.md|Projects/launcher']
  .map(s => { const [n, d] = s.split('|'); return { n, d, i: 'file', k: 'File' } });
let WINS = [{ n: 'Launcher plan', d: 'Code editor, workspace 2', app: 'Code editor' }, { n: 'Rust book', d: 'Firefox, workspace 1', app: 'Firefox' }, { n: 'Mix for working', d: 'Music, workspace 3', app: 'Music' }].map(w => ({ ...w, i: 'win', k: 'Window' }));
const HELP = {
  'Look': [['wallpaper', 'Pick a shader, change it, make an image'], ['shader edit', 'Write your own GLSL and see it live'], ['theme', 'Change the colors']],
  'Plugins': [['weather', 'Rain and temperature (Lua)'], ['todo', 'Your list (JavaScript)'], ['life', 'A page made of characters (Lua)'], ['plugin', 'Installed plugins and what they may do']],
  'Tools': [['12 * 7.5', 'Sums, as you type'], ['5 mi to km', 'Units'], ['time tokyo', 'Time in another city'], ['timer 5m tea', 'Countdown in the log']],
  'System': [['$ git status', 'Run a shell command'], ['volume 40', 'Set the sound'], ['battery', 'Charge and time left'], ['clear', 'Empty the log'], ['theme nord && wallpaper earth', 'Two commands in one line']],
};
const CMDS = Object.values(HELP).flat().filter(c => /^[a-z]/.test(c[0]) && !/&&/.test(c[0])).concat([['help', 'Everything you can type'], ['export koi 1920x1080', 'Make an image from a shader']]).map(([n, d]) => ({ n, d, i: 'cmd', k: 'Command', run: n }));
const THEMES = {
  'gruvbox': { bg: '#1d2021', surface: '#3c3836', fg: '#fbf1c7', dim: '#bdae93', accent: '#8ec07c', good: '#b8bb26', warn: '#fabd2f', error: '#fb4934', info: '#83a598' },
  'gruvbox-light': { light: 1, bg: '#fbf1c7', surface: '#ebdbb2', fg: '#3c3836', dim: '#665c54', accent: '#3a6e4d', good: '#79740e', warn: '#b57614', error: '#9d0006', info: '#076678' },
  'nord': { bg: '#2e3440', surface: '#434c5e', fg: '#eceff4', dim: '#b4bfd0', accent: '#88c0d0', good: '#a3be8c', warn: '#ebcb8b', error: '#bf616a', info: '#81a1c1' },
  'rose-pine': { bg: '#191724', surface: '#2f2b41', fg: '#e0def4', dim: '#a9a5c4', accent: '#ebbcba', good: '#9ccfd8', warn: '#f6c177', error: '#eb6f92', info: '#c4a7e7' },
};
const RAIN = [0, 0, 0, 0, 0, 0, 0, 0, .2, .4, .2, 0, 0, 0, .3, .9, 1.8, 3.1, 4.2, 3.4, 2.2, 1.1, .4, .1], TEMP = [7, 7, 6, 6, 6, 6, 7, 7, 8, 9, 10, 11, 11, 11, 11, 10, 10, 9, 9, 8, 8, 8, 7, 7];
const WEEK = [['Rain', 6, 11], ['Showers', 5, 9], ['Cloudy', 3, 8], ['Clear', 0, 6], ['Clear', -1, 5], ['Cloudy', 2, 7], ['Rain', 5, 10]];
const PLUGINS = [
  { id: 'weather', n: 'Weather', lang: 'Lua', d: 'Rain and temperature. Runs every 30 minutes.', on: 1, perms: [['internet', 'Internet', 'Only api.open-meteo.com', 1], ['notify', 'Notifications', 'Tells you before it rains', 1]],
    src: `local URL = "https://api.open-meteo.com/v1/forecast"\n\ncommand("weather", function(args)\n  local w = http.json(URL, { cache = "30m" })\n\n  page.open {\n    title = "Weather",\n    cards = {\n      -- a live GLSL shader, fed by the forecast\n      shader { "rain", amount = w.rain[now.hour] / 2 },\n      chart  { "bars", values = w.rain, unit = "mm" },\n    },\n  }\nend)` },
  { id: 'todo', n: 'Todo', lang: 'JavaScript', d: 'A list with due days.', on: 1, perms: [['notify', 'Notifications', 'Reminds you on the day', 1]],
    src: `command("todo", args => {\n  if (args.length) db.insert("todo", { text: args.join(" ") });\n\n  page.open({\n    title: "Todo",\n    cards: [\n      form({ text: "", due: ["Today", "Tomorrow", "Later"] }, add),\n      list(db.all("todo"), { check: done, remove }),\n    ],\n  });\n});` },
  { id: 'life', n: 'Life', lang: 'Lua', d: 'Conway\u2019s Game of Life, drawn with characters.', on: 1, perms: [],
    src: `command("life", function()\n  local g = grid.new(64, 20)\n\n  page.open {\n    title = "Life",\n    cards = { g },\n    -- keeps running while the page is open\n    frame = function() step(g) end,\n    keys  = { space = pause, n = new_board },\n  }\nend)` },
  { id: 'git-projects', n: 'Git projects', lang: 'JavaScript', d: 'Finds your repositories and shows what isn\u2019t committed.', on: 0, perms: [['exec', 'Run a program', 'git. It can read and change your repositories', 0, 1], ['files', 'Files', 'Only the Projects folder', 0]],
    src: `search(async q => {\n  const repos = await files.find("Projects", ".git");\n  return repos.filter(r => match(q, r.name));\n});\n\ncommand("dirty", async () => {\n  for (const r of await files.find("Projects", ".git"))\n    log(r.name, await exec("git", ["-C", r.path, "status", "-s"]));\n});` },
];
const STARTER = `// @name Tide
// @param bands 2.0..24.0 = 9.0 Bands
// @param drift 0.0..2.0 = 0.6 Drift
// @fps 30

void mainImage(out vec4 color, in vec2 p) {
  vec2 uv = p / resolution;
  float wave = sin(uv.x * 5.0 + time * drift) * 0.05
             + sin(uv.x * 11.0 - time * drift) * 0.02;
  float h = floor((uv.y + wave) * bands) / bands;

  // theme colors come in as accent, bg, fg...
  color = vec4(mix(accent.rgb, bg.rgb, h), 1.0);
}`;

/* ---------- state ---------- */
const now0 = Date.now();
let S = { open: true, page: null, tab: 0, style: 'panel', theme: 'gruvbox', wall: 'mountains', p: {}, hour: null, move: true, src: STARTER, plug: 'weather', rainAt: 17,
  perm: Object.fromEntries(PLUGINS.map(p => [p.id, { on: !!p.on, ...Object.fromEntries(p.perms.map(x => [x[0], !!x[3]])) }])),
  todos: [{ t: 'Pick a name for the launcher', due: 'Today' }, { t: 'Buy a longer HDMI cable', due: 'Tomorrow' }, { t: 'Try the dunes wallpaper at sunset', due: 'Later' }, { t: 'Reply about the spare desk', due: 'Today', done: 1 }] };
const LOG = [
  { c: 'timer 10m tea', at: now0 - 228e3, end: now0 + 372e3, tag: 'tea' },
  { c: 'weather', by: 'plugin, every 30 min', at: now0 - 11 * 6e4, h: 'Rain from 14:00, heaviest around 18:00. Take an umbrella.' },
  { c: '$ git status', at: now0 - 26 * 6e4, h: '<pre>On branch main\n<span class="ok">nothing to commit, working tree clean</span></pre>' },
  { c: '18 * 1.21', at: now0 - 51 * 6e4, h: '<span class="big">21.78</span>' },
];
let sel = 0, rows = [], hist = [], hi = -1;
const q = $('q');

/* ---------- shaders: one renderer for the wallpaper, one for cards ---------- */
const hex = h => [1, 3, 5].map(i => parseInt(h.slice(i, i + 2), 16) / 255);
const meta = src => ({ fps: +(src.match(/@fps (\d+)/) || [0, 30])[1], anim: /uniform float time|@animated/.test(src) || /mainImage/.test(src), date: /uniform vec4 date/.test(src),
  params: [...src.matchAll(/@param (\w+) (-?[\d.]+)\.\.(-?[\d.]+) = (-?[\d.]+) (.*)/g)].map(m => ({ id: m[1], min: +m[2], max: +m[3], def: +m[4], int: !/\./.test(m[2].concat(m[4])), label: m[5].replace(/ @follow.*/, '') })).filter(p => p.id !== 'fade') });
const source = n => n !== 'mine' ? SHADERS[n] : `#version 300 es\nprecision highp float;\nout vec4 _o;\nuniform vec2 resolution;\nuniform float time,dark;\nuniform vec4 date,bg,surface,fg,dim,accent,good,warn,error,info;\n${meta(S.src).params.map(p => `uniform float ${p.id};`).join('\n')}\n#line 1\n${S.src}\nvoid main(){vec4 c=vec4(0,0,0,1);mainImage(c,gl_FragCoord.xy);_o=c;}`;
function Renderer(cv) {
  const gl = cv.getContext('webgl2', { antialias: false }); if (!gl) return null;
  let par, vs, cache = {};
  const init = () => {
    cache = {}; par = gl.getExtension('KHR_parallel_shader_compile');
    vs = gl.createShader(gl.VERTEX_SHADER); gl.shaderSource(vs, '#version 300 es\nin vec2 a;void main(){gl_Position=vec4(a,0.,1.);}'); gl.compileShader(vs);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer()); gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    gl.bindTexture(gl.TEXTURE_2D, gl.createTexture()); gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4)); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
  };
  init(); cv.addEventListener('webglcontextlost', e => e.preventDefault()); cv.addEventListener('webglcontextrestored', init);
  const get = (n, wait) => {          // null while compiling, false when it failed
    const src = source(n), key = n === 'mine' ? src : n; let e = cache[key];
    if (!e) {
      const f = gl.createShader(gl.FRAGMENT_SHADER), p = gl.createProgram(); gl.shaderSource(f, src); gl.compileShader(f);
      gl.attachShader(p, vs); gl.attachShader(p, f); gl.bindAttribLocation(p, 0, 'a'); gl.linkProgram(p); e = cache[key] = { p, f, m: meta(n === 'mine' ? S.src : src) };
    }
    if (e.ok === undefined) {
      if (par && !wait && !gl.getProgramParameter(e.p, par.COMPLETION_STATUS_KHR)) return null;
      e.ok = gl.getProgramParameter(e.p, gl.LINK_STATUS); e.u = {}; if (!e.ok) e.err = gl.getShaderInfoLog(e.f) || 'It did not compile';
      else for (let i = gl.getProgramParameter(e.p, gl.ACTIVE_UNIFORMS); i--;) { const a = gl.getActiveUniform(e.p, i); e.u[a.name] = [gl.getUniformLocation(e.p, a.name), a.type] }
    }
    return e.ok ? e : false;
  };
  const draw = (n, w, h, o = {}) => {
    const e = get(n, o.wait); if (!e) return e;
    if (cv.width !== w || cv.height !== h) { cv.width = w; cv.height = h }
    gl.useProgram(e.p); gl.viewport(0, 0, w, h);
    const set = (k, ...v) => { const u = e.u[k]; if (u) u[1] === gl.INT ? gl.uniform1i(u[0], v[0]) : gl['uniform' + v.length + 'f'](u[0], ...v) };
    const d = new Date(), T = THEMES[S.theme];
    set('sk_height', h); set('resolution', w, h); set('photoSize', 1, 1); set('cell', h / 60, h / 30); set('time', o.t ?? 14); set('dark', T.light ? 0 : 1); set('wallpaper', 1); set('touchAge', 99);
    set('date', d.getFullYear(), d.getMonth() + 1, d.getDate(), o.hour == null ? d.getHours() * 3600 + d.getMinutes() * 60 + d.getSeconds() : o.hour * 3600);
    for (const k in T) if (k !== 'light') set(k, ...hex(T[k]), 1); set('link', ...hex(T.info), 1);
    for (const p of e.m.params) set(p.id, (o.p || {})[p.id] ?? p.def);
    gl.clearColor(0, 0, 0, 0); gl.disable(gl.SCISSOR_TEST); gl.clear(gl.COLOR_BUFFER_BIT);
    const strips = o.strips || 1; if (strips > 1) gl.enable(gl.SCISSOR_TEST);     // big images in strips, so no single draw takes too long
    for (let i = 0; i < strips; i++) { if (strips > 1) { const a = Math.floor(h * i / strips); gl.scissor(0, a, w, Math.floor(h * (i + 1) / strips) - a) } gl.drawArrays(gl.TRIANGLES, 0, 3); if (strips > 1) gl.flush() }
    return e;
  };
  return { get, draw, cv, max: gl.getParameter(gl.MAX_RENDERBUFFER_SIZE), err: n => cache[n === 'mine' ? source(n) : n]?.err };
}
const W = Renderer($('wall')), C = Renderer(document.createElement('canvas'));
const DEFAULTS = { windows: { d1: .4, d2: .7, d3: .3, d4: .8, d5: .5, d6: .6, d7: .9 } };
const params = n => ({ ...DEFAULTS[n], ...S.p[n] });
let scale = 1, last = 0, prevRaf = 0, slow = 0, dirty = true, shown = null, live = [], thumbs = [], t0 = performance.now(), lifeAt = 0;
function paintWall(now) {
  const el = $('desk'), dpr = Math.min(devicePixelRatio || 1, 2), w0 = el.clientWidth * dpr, h0 = el.clientHeight * dpr;
  const k = Math.min(1, Math.sqrt(2.2e6 / (w0 * h0))) * scale, w = Math.max(2, Math.round(w0 * k)), h = Math.max(2, Math.round(h0 * k));
  const o = { t: S.move ? 14 + (now - t0) / 1000 : 14, hour: S.hour };
  if (W.draw(S.wall, w, h, { ...o, p: params(S.wall) })) { shown = S.wall; dirty = false }
  else if (shown && shown !== S.wall) W.draw(shown, w, h, { ...o, p: params(shown) });      // keep the old one until the new one is ready
}
function copy(cv, n, o) {
  const w = cv.width, h = cv.height, e = C.draw(n, w, h, o); if (!e) return e;
  const x = cv.getContext('2d'); if (!o.clear) { x.fillStyle = THEMES[S.theme].bg; x.fillRect(0, 0, w, h) } else x.clearRect(0, 0, w, h);
  x.drawImage(C.cv, 0, 0, w, h, 0, 0, w, h); return e;
}
function frame(now) {
  requestAnimationFrame(frame); if (document.hidden) { prevRaf = 0; return }
  const gap = now - prevRaf; prevRaf = now;
  if (W) {
    const m = meta(source(S.wall)), move = S.move && m.anim;
    if (dirty || (move && now - last >= 1000 / Math.min(m.fps, 30) - 4)) { last = now; paintWall(now) }
    if (move && gap < 1000) { slow = gap > 45 ? slow + 1 : Math.max(0, slow - .5); if (slow > 24 && scale > .4) { scale *= .75; slow = 0; dirty = true } }
  }
  if (C) {
    for (const c of live) if (now - (c.last || 0) >= 1000 / 24 - 4 && !(c.done && !S.move)) { const e = copy(c.cv, c.n, { t: 14 + (now - t0) / 1000, hour: S.hour, clear: c.clear, p: c.p() }); c.last = now; if (e) c.done = 1; if (e !== null && c.after) c.after(e) }
    if (thumbs.length) { const c = thumbs[0], e = copy(c, c.dataset.n, { t: 14, hour: S.hour, p: params(c.dataset.n) }); if (e !== null) thumbs.shift() }
  }
  if (life.on && S.page === 'life' && S.open && now - lifeAt > 110) { lifeAt = now; life.step(); life.show() }
}

/* ---------- sums, units, matching ---------- */
function sum(s) {                       // small parser, no eval
  let i = 0; s = s.replace(/\s+/g, '').replace(/×/g, '*').replace(/÷/g, '/');
  const num = () => { if (s[i] === '(') { i++; const v = add(); if (s[i++] !== ')') throw 0; return v } if (s[i] === '-') { i++; return -pow() } const m = s.slice(i).match(/^(\d+\.?\d*|\.\d+)%?/); if (!m) throw 0; i += m[0].length; return m[0].endsWith('%') ? parseFloat(m[0]) / 100 : +m[0] };
  const pow = () => { const a = num(); return s[i] === '^' ? (i++, a ** pow()) : a };
  const mul = () => { let a = pow(); while (/[*/]/.test(s[i] || '')) a = s[i++] === '*' ? a * pow() : a / pow(); return a };
  const add = () => { let a = mul(); while (/[+-]/.test(s[i] || '')) a = s[i++] === '+' ? a + mul() : a - mul(); return a };
  const v = add(); if (i < s.length || !isFinite(v)) throw 0; return +v.toPrecision(12);
}
const UNITS = { m: ['l', 1], km: ['l', 1000], cm: ['l', .01], mm: ['l', .001], mi: ['l', 1609.344], ft: ['l', .3048], in: ['l', .0254], yd: ['l', .9144], kg: ['w', 1], g: ['w', .001], lb: ['w', .45359237], oz: ['w', .028349523125], l: ['v', 1], ml: ['v', .001], gal: ['v', 3.785411784], mb: ['d', 1], gb: ['d', 1000], tb: ['d', 1e6], min: ['t', 1], h: ['t', 60], day: ['t', 1440] };
function answer(s) {
  if (/^[\d\s.+\-*/()%^×÷]+$/.test(s) && /\d\s*[+\-*/%^×÷]/.test(s)) try { return { v: sum(s).toLocaleString('en', { maximumFractionDigits: 10 }), d: 'Sum' } } catch { return }
  const m = s.toLowerCase().match(/^(-?[\d.]+)\s*([a-z]+)\s+(?:to|in)\s+([a-z]+)$/); if (!m) return;
  const [, n, a, b] = m; if (a === 'c' && b === 'f') return { v: +(n * 9 / 5 + 32).toFixed(2) + ' °F', d: 'Temperature' }; if (a === 'f' && b === 'c') return { v: +((n - 32) * 5 / 9).toFixed(2) + ' °C', d: 'Temperature' };
  if (UNITS[a] && UNITS[b] && UNITS[a][0] === UNITS[b][0]) return { v: +(n * UNITS[a][1] / UNITS[b][1]).toPrecision(8) + ' ' + b, d: 'Units' };
}
function fuzzy(s, t) {                  // score and the letters that matched
  const a = s.toLowerCase(), b = t.toLowerCase(), at = b.indexOf(a);
  if (at >= 0) return { v: 100 - at + (at === 0 || b[at - 1] === ' ' ? 60 : 0) - b.length * .1, on: [...a].map((_, i) => at + i) };
  const on = []; let v = 0, j = -1; for (const ch of a) { const k = b.indexOf(ch, j + 1); if (k < 0) return null; v += k === j + 1 ? 6 : (k === 0 || /[\s\-]/.test(b[k - 1])) ? 8 : -(k - j); on.push(k); j = k }
  return v > 0 ? { v, on } : null;
}
const mark = (t, on) => [...t].map((c, i) => on?.includes(i) ? `<mark>${esc(c)}</mark>` : esc(c)).join('');

/* ---------- the prompt and its results ---------- */
const ZONES = { tokyo: 'Asia/Tokyo', london: 'Europe/London', 'new york': 'America/New_York', delhi: 'Asia/Kolkata', mumbai: 'Asia/Kolkata', kathmandu: 'Asia/Kathmandu', sydney: 'Australia/Sydney', berlin: 'Europe/Berlin', paris: 'Europe/Paris', 'san francisco': 'America/Los_Angeles', dubai: 'Asia/Dubai', singapore: 'Asia/Singapore' };
function results(s) {
  if (s[0] === '$') return [{ n: s.slice(1).trim() || 'Type a shell command', d: 'Output goes in the log', i: 'term', k: 'Shell', run: s }];
  const out = [], a = answer(s); if (a) out.push({ n: a.v, d: a.d, i: 'sum', k: 'Keep in log', big: 1, run: s });
  const first = s.split(/\s|&&/)[0].toLowerCase();
  const exact = a ? 0 : /\s/.test(s) && RUN[first]; if (exact) out.push({ n: s, d: 'Run this', i: 'cmd', k: 'Command', run: s });
  const plug = PLUGINS.filter(p => S.perm[p.id].on).map(p => p.id);
  const pool = [...APPS, ...WINS, ...CMDS.filter(c => !PLUGINS.some(p => p.id === c.n) || plug.includes(c.n)), ...FILES, ...(plug.includes('todo') ? S.todos.filter(t => !t.done).map(t => ({ n: t.t, d: t.due, i: 'plug', k: 'Todo plugin', run: 'todo' })) : [])];
  out.push(...pool.map(r => { const f = fuzzy(s, r.n); return f && { ...r, on: f.on, v: f.v + (r.k === 'App' ? 12 : 0) + (r.k === 'Command' ? 6 : 0) } }).filter(r => r && r.run !== (exact && s)).sort((x, y) => y.v - x.v).slice(0, 7));
  out.push({ n: `Search the web for “${s}”`, d: 'Opens your browser', i: 'find', k: 'Web', web: 1 });
  return out;
}
function drawRows() {
  $('body').innerHTML = `<div role="listbox" aria-label="Results">${rows.map((r, i) => `<div class="row" role="option" id="r${i}" data-row="${i}" aria-selected="${i === sel}">${tile(r.i, r.c)}<div class="t"><b class="${r.big ? 'big' : ''}" style="font-weight:500">${mark(r.n, r.on)}</b><span>${esc(r.d)}</span></div><small>${r.k}</small></div>`).join('')}</div>`;
  q.setAttribute('aria-activedescendant', 'r' + sel); $('r' + sel)?.scrollIntoView({ block: 'nearest' });
}
function foot(...h) { $('foot').innerHTML = h.map(([k, t]) => `<span><kbd>${k}</kbd> ${t}</span>`).join('') }
function logItem(e) {
  let h = e.h || ''; if (e.end) { const l = Math.max(0, e.end - Date.now()), s = Math.ceil(l / 1000); h = l ? `<span class="big" data-end="${e.end}">${Math.floor(s / 60)}:${pad(s % 60)}</span> <span class="dim">until ${esc(e.tag)}, at ${hm(new Date(e.end))}</span>` : `<span class="ok">${esc(e.tag[0].toUpperCase() + e.tag.slice(1))} is ready.</span>` }
  return `<article class="log"><header><i>›</i><button data-a="again" data-c="${esc(e.c)}" title="Put this in the prompt">${esc(e.c)}</button>${e.by ? `<span>${esc(e.by)}</span>` : ''}<time>${hm(new Date(e.at))}</time></header><div>${h}</div></article>`;
}
function home() {
  $('body').innerHTML = `<div id="pins">${APPS.filter(a => a.pin).map(a => `<button data-a="app" data-n="${esc(a.n)}">${tile(a.i, a.c)}<span>${esc(a.n)}</span></button>`).join('')}</div>${LOG.map(logItem).join('') || '<p class="dim">The log is empty. What you run shows up here.</p>'}`;
}
const idOf = e => e.id ? '#' + e.id : JSON.stringify(e.dataset);
function render() {
  const was = document.activeElement, key = was && $('panel').contains(was) && was !== q && idOf(was); draw();
  if (key && !was.isConnected && S.open && S.page) [...$('panel').querySelectorAll('button,input,select,textarea')].find(e => idOf(e) === key)?.focus({ preventScroll: true });
}
function draw() {
  const pg = PAGES[S.page]; live = []; thumbs = [];
  document.body.className = S.style; $('panel').hidden = !S.open; $('show').hidden = S.open; $('panel').classList.toggle('see', S.page === 'wallpaper');
  $('bar').hidden = !!pg; $('head').hidden = !pg; q.setAttribute('aria-expanded', !pg);
  $('style').innerHTML = [['panel', 'Panel'], ['side', 'Side'], ['full', 'Full screen']].map(([v, l]) => `<button data-a="style" data-v="${v}" aria-pressed="${S.style === v}">${l}</button>`).join('');
  if (!S.open) return;
  if (pg) {
    $('head').innerHTML = `<button class="ico" data-a="back" aria-label="Back to the prompt">${svg('back')}</button><h2>${pg.t}</h2>${pg.by ? `<small>${pg.by}</small>` : ''}<div id="tabs">${(pg.tabs || []).map((t, i) => `<button class="tab" data-a="tab" data-i="${i}" aria-pressed="${S.tab === i}">${t}</button>`).join('')}</div>`;
    $('body').innerHTML = pg.html(); pg.after?.(); foot(['Esc', 'back to the prompt'], ...(pg.keys || [['Tab', 'next control']]));
  } else {
    const s = q.value.trim(); rows = s ? results(s) : []; sel = Math.min(sel, Math.max(0, rows.length - 1));
    s ? drawRows() : home(); s ? foot(['↑ ↓', 'choose'], ['Enter', 'run'], ['Tab', 'complete'], ['Esc', 'clear']) : foot(['↑', 'last command'], ['help', 'everything you can type'], ['Esc', 'close']);
  }
}

/* ---------- commands ---------- */
const say = (c, h, x) => { LOG.unshift({ c, h, at: Date.now(), ...x }); if (LOG.length > 40) LOG.pop() };
const open = (p, tab = 0) => { S.page = p; S.tab = tab; $('body').scrollTop = 0 };
const go = p => { S.page = p; if (!p) { S.tab = 0; if (fine) setTimeout(() => q.focus()) } };
const need = (id, what) => { if (!S.perm[id].on) { say(what, `${esc(id)} isn’t installed. See <b>plugin</b>.`); return true } };
const SHELL = { 'git status': 'On branch main\n<span class="ok">nothing to commit, working tree clean</span>', 'uname -r': '6.18.69', 'ls': 'Cargo.toml  crates  docs  plugins  shaders', 'df -h /': 'Filesystem  Size  Used Avail Use%\n/dev/root   468G  211G  234G  48%' };
const RUN = {
  help: () => open('help'), theme: (a, c) => { const t = a.join('-'); if (THEMES[t]) { S.theme = t; look(); say(c, `Theme is now ${t}.`) } else open('theme') },
  wallpaper: (a, c) => { const n = a.join('-'); if (n && SHADERS[n]) { S.wall = n; dirty = true; say(c, `Wallpaper is now ${n}.`) } else open('wallpaper') },
  shader: (a, c) => a[0] === 'export' ? RUN.export(a.slice(1), c) : open(a[0] === 'edit' || a[0] === 'new' ? 'edit' : 'wallpaper'),
  export: (a, c) => { const sz = a.find(x => /^\d+x\d+$/.test(x)), n = a.find(x => SHADERS[x] || x === 'mine') || S.wall; exportImage(n, sz, c) },
  weather: (a, c) => need('weather', c) || open('weather'), life: (a, c) => need('life', c) || open('life'), plugin: () => open('plugin'), plugins: () => open('plugin'),
  todo: (a, c) => { if (need('todo', c)) return; if (a.length) { S.todos.unshift({ t: a.join(' '), due: 'Today' }); say(c, 'Added to your list.') } else open('todo') },
  clear: () => { LOG.length = 0 }, battery: (a, c) => say(c, '72%, about 4 h 10 min left<div class="meter"><i style="width:72%"></i></div>'),
  volume: (a, c) => { const v = Math.max(0, Math.min(100, parseInt(a[0]) || 0)); say(c, `Volume ${v}%<div class="meter"><i style="width:${v}%"></i></div>`) },
  time: (a, c) => { const z = a.join(' ').toLowerCase(); say(c, !z || ZONES[z] ? `<span class="big">${new Date().toLocaleTimeString('en-GB', { timeZone: ZONES[z], hour: '2-digit', minute: '2-digit' })}</span> <span class="dim">${esc(z || 'here')}, ${new Date().toLocaleDateString('en-GB', { timeZone: ZONES[z], weekday: 'long' })}</span>` : `This mockup knows ${Object.keys(ZONES).join(', ')}.`) },
  timer: (a, c) => { const m = (a[0] || '').match(/^(\d+(?:\.\d+)?)(s|m|h)?$/); if (!m) return say(c, 'Try <b>timer 5m tea</b>'); say(c, '', { end: Date.now() + m[1] * { s: 1e3, m: 6e4, h: 36e5 }[m[2] || 'm'], tag: a.slice(1).join(' ') || 'timer' }) },
};
function launch(n) { $('wname').textContent = n; $('win').hidden = false; S.open = false; if (!WINS.some(w => w.app === n)) WINS.unshift({ n, d: 'Workspace 1', i: 'win', k: 'Window', app: n }) }
function exec(line) {
  hist.unshift(line); hi = -1; q.value = ''; sel = 0;
  for (const c of line.split('&&').map(s => s.trim()).filter(Boolean)) {
    if (c[0] === '$') { const k = c.slice(1).trim(); say(c, SHELL[k] ? `<pre>${SHELL[k]}</pre>` : `Shell commands are only pretend in this mockup. These have sample output: ${Object.keys(SHELL).map(x => '<b>$ ' + x + '</b>').join(', ')}.`); continue }
    const a = answer(c); if (a) { say(c, `<span class="big">${esc(a.v)}</span>`); continue }
    const [n, ...args] = c.split(/\s+/); const f = Object.hasOwn(RUN, n.toLowerCase()) && RUN[n.toLowerCase()];
    if (f) f(args, c); else say(c, `No command called ${esc(n)}. Type <b>help</b> to see them all.`);
  }
  render(); if (S.page && fine) ($('body').querySelector('[aria-pressed=true],[aria-selected=true],input,textarea,button') || $('head').firstChild).focus({ preventScroll: true });
}
function pick(r) { if (!r) return; if (r.run) return exec(r.run); launch(r.app || (r.web ? 'Firefox' : r.k === 'File' ? r.n : r.n)); q.value = ''; render() }
function exportImage(n, size, c) {
  let [w, h] = (size || (fine ? '2560x1440' : '1280x720')).split('x').map(Number); if (!C) return say(c, 'This browser has no WebGL 2, so it can’t draw shaders.');
  const k = Math.min(1, (fine ? 3840 : 1920) / Math.max(w, h), C.max / Math.max(w, h)); w = Math.max(16, Math.round(w * k)); h = Math.max(16, Math.round(h * k));
  const e = { c, h: `<span class="dim">Drawing ${n} at ${w}×${h}…</span>`, at: Date.now() }; LOG.unshift(e);
  setTimeout(() => {
    const t = performance.now(), cv = document.createElement('canvas'); cv.width = w; cv.height = h;
    if (!copy(cv, n, { t: 14, hour: S.hour, p: params(n), wait: 1, strips: 12 })) { e.h = 'That shader didn’t compile.'; return render() }
    C.cv.width = C.cv.height = 2;
    cv.toBlob(b => { e.h = `<img src="${URL.createObjectURL(b)}" alt="${esc(n)} as an image" width="${w}" height="${h}" style="height:auto"><b>${esc(n)}.png</b> <span class="dim">${w}×${h}, ${(b.size / 1e6).toFixed(1)} MB, ${((performance.now() - t) / 1000).toFixed(1)} s. The real one saves a file; here, copy it from the picture’s menu.</span>`; if (!S.page) render() }, 'image/png');
  }, 60);
}

/* ---------- pages ---------- */
const slider = (p, v) => `<label class="f" for="p-${p.id}"><span>${esc(p.label)}</span><output id="o-${p.id}">${p.id === 'hour' ? clock(v) : +(+v).toFixed(2)}</output><input type="range" id="p-${p.id}" data-p="${p.id}" min="${p.min}" max="${p.max}" step="${p.step || (p.int ? 1 : .01)}" value="${v}"></label>`;
const clock = v => pad(Math.floor(v)) + ':' + pad(Math.round(v % 1 * 60));
const toggle = (id, l, d, on, a) => `<label class="sw"><input type="checkbox" role="switch" id="${id}" data-s="${a}" ${on ? 'checked' : ''}><span>${esc(l)}<small>${esc(d)}</small></span></label>`;
const nowH = () => new Date().getHours() + new Date().getMinutes() / 60;
const PAGES = {
  wallpaper: {
    t: 'Wallpaper', keys: [['← ↑ ↓ →', 'move'], ['Enter', 'use it'], ['Tab', 'to the settings']],
    html() {
      const m = meta(source(S.wall)), names = Object.keys(SHADERS).filter(n => n !== 'rain'); if (S.wall === 'mine') names.unshift('mine');
      return `<div class="cols"><div class="walls">${names.map(n => `<button data-a="wall" data-n="${n}" aria-pressed="${n === S.wall}"><canvas width="232" height="145" data-n="${n}"></canvas>${n === 'mine' ? 'My shader' : n[0].toUpperCase() + n.slice(1).replace(/-/g, ' ')}</button>`).join('')}</div>
      <div><h3>Settings</h3>${m.date ? slider({ id: 'hour', label: 'Hour of the day', min: 0, max: 23.75, step: .25 }, S.hour ?? Math.round(nowH() * 4) / 4) : ''}${m.params.map(p => slider(p, params(S.wall)[p.id] ?? p.def)).join('')}
      ${toggle('move', 'Animate', m.anim ? `Up to ${m.fps} frames a second` : 'This one is a still picture', S.move, 'move')}
      <div class="btns"><button class="btn go" data-a="peek">See the desktop</button><button class="btn" data-a="export">Make an image</button><button class="btn" data-a="cmd" data-c="shader edit">Write a shader</button></div></div></div>`;
    },
    after() { if (C) thumbs = [...document.querySelectorAll('.walls canvas')] },
  },
  edit: {
    t: 'Shader editor', keys: [['Tab', 'next control']],
    html: () => `<div class="cols"><div><label for="src"><h3>GLSL</h3></label><textarea id="src" spellcheck="false" autocapitalize="off">${esc(S.src)}</textarea></div><div><h3>Live picture</h3><canvas id="prev" width="640" height="400"></canvas><p id="err" role="status" style="margin-top:8px;font:14px/1.45 var(--mono);white-space:pre-wrap"></p><div id="eps"></div><div class="btns"><button class="btn go" data-a="usemine">Use as wallpaper</button><button class="btn" data-a="reset">Start again</button></div></div></div>`,
    after() { this.sliders(); if (C) live = [{ cv: $('prev'), n: 'mine', p: () => params('mine'), after: e => { const el = $('err'); if (el) el.innerHTML = e ? '<span class="ok">Compiles. Lines that start with @param become sliders.</span>' : esc((C.err('mine') || '').replace(/ERROR: 0:(\d+): /g, 'Line $1: ').replace(/\0/g, '').trim()) } }] },
    sliders() { const k = meta(S.src).params, sig = k.map(p => p.id + p.min + p.max + p.label).join(); if ($('eps').dataset.sig === sig) return; $('eps').dataset.sig = sig; $('eps').innerHTML = k.map(p => slider(p, params('mine')[p.id] ?? p.def)).join('') },
  },
  weather: {
    t: 'Weather', by: 'Lua plugin', tabs: ['Today', 'Week'], keys: [['← →', 'change the hour']],
    html() {
      if (!S.perm.weather.internet) return `<h3>Weather can’t get the forecast</h3><p>You turned off its internet access.</p><div class="btns"><button class="btn go" data-a="cmd" data-c="plugin">Open its permissions</button></div>`;
      if (S.tab) return `<div>${WEEK.map(([c, lo, hi], i) => { const d = new Date(Date.now() + i * 864e5), x = v => (v + 3) / 17 * 100; return `<div class="day"><b>${i ? d.toLocaleDateString('en', { weekday: 'long' }) : 'Today'}</b><span class="dim">${c}</span><div class="rng"><i style="left:calc(${x(lo)}% + 26px);width:calc(${x(hi) - x(lo)}% - 44px)"></i><span style="left:calc(${x(lo)}% - 8px);width:28px;text-align:right">${lo}°</span><span style="left:calc(${x(hi)}% - 10px)">${hi}°</span></div></div>` }).join('')}</div>`;
      const h = S.rainAt; return `<div class="cols"><div class="sky"><canvas id="sky" width="640" height="330" aria-label="Live rain shader" role="img"></canvas><div><strong id="wt">${TEMP[h]}°</strong><span id="wd"></span></div></div><div><h3>Rain by the hour, mm</h3><div class="bars" role="group" aria-label="Hours">${RAIN.map((v, i) => `<button data-a="hour" data-i="${i}" aria-pressed="${i === h}" aria-label="${pad(i)}:00, ${v} mm"><i style="height:${v / 4.2 * 100}%"></i></button>`).join('')}</div><div class="axis"><span>00</span><span>06</span><span>12</span><span>18</span><span>24</span></div><p class="dim" style="margin-top:10px">Pick an hour. The plugin sends its rain to the shader, so the picture follows the forecast.</p></div></div>`;
    },
    after() { if ($('sky')) { this.at(S.rainAt); if (C) live = [{ cv: $('sky'), n: 'rain', clear: 1, p: () => ({ amount: Math.min(2, RAIN[S.rainAt] / 2), speed: 1.1 }) }] } },
    at(h) { S.rainAt = (h + 24) % 24; h = S.rainAt; $('wt').textContent = TEMP[h] + '°'; $('wd').textContent = `${pad(h)}:00, ${RAIN[h] ? RAIN[h] + ' mm of rain' : 'dry'}`; document.querySelectorAll('.bars button').forEach((b, i) => b.setAttribute('aria-pressed', i === h)) },
    key(e) { if (S.tab || !$('sky')) return; const d = { ArrowLeft: -1, ArrowRight: 1 }[e.key]; if (d) { this.at(S.rainAt + d); e.preventDefault() } },
  },
  todo: {
    t: 'Todo', by: 'JavaScript plugin', tabs: ['Open', 'Done'], keys: [['Enter', 'add'], ['Space', 'tick']],
    html: () => { const L = S.todos.map((t, i) => [t, i]).filter(([t]) => !!t.done === !!S.tab); return `${S.tab ? '' : `<form class="add" id="add"><input id="newtodo" aria-label="New todo" placeholder="Something to do" autocomplete="off"><select id="due" aria-label="Due"><option>Today<option>Tomorrow<option>Later</select><button class="btn go">Add</button></form>`}${L.map(([t, i]) => `<div class="todo"><label><input type="checkbox" id="t${i}" data-t="${i}" ${t.done ? 'checked' : ''}><span>${esc(t.t)}</span></label><small class="dim">${esc(t.due)}</small><button class="ico" data-a="deltodo" data-i="${i}" aria-label="Remove ${esc(t.t)}"><svg viewBox="0 0 24 24"><path d="M6 6l12 12M18 6L6 18"/></svg></button></div>`).join('') || '<p class="dim">Nothing here.</p>'}` },
  },
  plugin: {
    t: 'Plugins', keys: [['Tab', 'next control']],
    html() {
      const p = PLUGINS.find(x => x.id === S.plug), P = S.perm[p.id];
      return `<div class="cols" style="grid-template-columns:repeat(auto-fit,minmax(min(100%,270px),1fr))"><div>${PLUGINS.map(x => `<button class="row" data-a="plug" data-n="${x.id}" aria-selected="${x.id === p.id}">${tile('plug')}<div class="t"><b style="font-weight:500">${x.n}</b><span>${x.lang}</span></div><small>${S.perm[x.id].on ? 'Installed' : 'Not installed'}</small></button>`).join('')}</div>
      <div><h3>${p.n}</h3><p>${p.d}</p><p class="dim">${P.on ? 'What it may do' : 'It asks to do this. You decide before it is installed.'}</p>${p.perms.map(([k, l, d]) => toggle('perm-' + k, l, d, P[k], 'perm')).join('') || '<p>It asks for nothing. No internet, no files, no programs.</p>'}
      <div class="btns">${P.on ? `${HELP.Plugins.some(h => h[0] === p.id) ? `<button class="btn go" data-a="cmd" data-c="${p.id}">Open</button>` : ''}<button class="btn" data-a="inst">Remove</button>` : '<button class="btn go" data-a="inst">Install</button>'}</div></div></div>
      <h3 style="margin-top:18px">${p.lang === 'Lua' ? 'main.lua' : 'main.js'} <span class="dim" style="font-weight:400">(draft API)</span></h3><pre class="code" tabindex="0">${esc(p.src)}</pre>`;
    },
  },
  theme: {
    t: 'Theme', html: () => Object.entries(THEMES).map(([n, t]) => `<button class="row" data-a="theme" data-n="${n}" aria-selected="${n === S.theme}"><span class="pal">${['bg', 'surface', 'accent', 'warn', 'error', 'info'].map(k => `<i style="background:${t[k]}"></i>`).join('')}</span><div class="t"><b style="font-weight:500">${n[0].toUpperCase() + n.slice(1).replace('-', ' ')}</b></div>${n === S.theme ? '<small>In use</small>' : ''}</button>`).join('') + '<p class="dim" style="margin-top:12px">Wallpapers get these colors too. Contour lines uses them directly, and most scenes have a day version for light themes.</p>',
  },
  help: { t: 'Help', html: () => `<div class="cols even">${Object.entries(HELP).map(([g, L]) => `<div class="cmds"><h3>${g}</h3>${L.map(([c, d]) => `<button data-a="cmd" data-c="${esc(c)}"><code>${esc(c)}</code><span>${esc(d)}</span></button>`).join('')}</div>`).join('')}</div>` },
  life: {
    t: 'Life', by: 'Lua plugin', keys: [['Space', 'pause'], ['N', 'new board']],
    html: () => `<div id="life" role="img" aria-label="Game of Life"></div><div class="btns" style="justify-content:center"><button class="btn go" data-a="lifego">${life.on ? 'Pause' : 'Play'}</button><button class="btn" data-a="lifestep">One step</button><button class="btn" data-a="lifenew">New board</button></div>`,
    after() { life.fit(); life.show() },
    key(e) { const a = { ' ': 'lifego', n: 'lifenew' }[e.key]; if (a && !(a === 'lifego' && e.target.tagName === 'BUTTON')) { ACT[a](); e.preventDefault() } },
  },
};
const life = {
  w: 64, h: 24, on: !still.matches, c: [],
  fresh() { this.c = Array.from({ length: this.w * this.h }, () => Math.random() < .28 ? 1 : 0) },
  step() { const { w, h, c } = this; this.c = c.map((v, i) => { const x = i % w, y = (i - x) / w; let n = 0; for (let a = -1; a < 2; a++) for (let b = -1; b < 2; b++) if (a || b) n += c[(y + a + h) % h * w + (x + b + w) % w]; return n === 3 || (v && n === 2) ? 1 : 0 }) },
  fit() { const d = $('desk').clientHeight, tall = S.style === 'panel' ? Math.min(620, d - 40) : d; $('life').style.fontSize = Math.min(($('body').clientWidth - 40) / this.w / .605, (tall - 190) / this.h / 1.06) + 'px' },
  show() { const el = $('life'); if (el) el.textContent = Array.from({ length: this.h }, (_, y) => this.c.slice(y * this.w, (y + 1) * this.w).map(v => v ? 'O' : '·').join('')).join('\n') },
};
life.fresh();

/* ---------- actions ---------- */
const hide = () => { S.open = false; $('win').hidden = true; render() }, show = () => { S.open = true; $('win').hidden = true; render(); if (fine && !S.page) q.focus() };
const ACT = {
  show, back: () => { go(null); render() }, closewin: () => { $('win').hidden = true }, app: d => { launch(d.n); render() }, again: d => { q.value = d.c; sel = 0; render(); q.focus() },
  cmd: d => { S.page = null; S.open = true; $('win').hidden = true; exec(d.c) }, type: d => { S.page = null; S.open = true; $('win').hidden = true; q.value = d.c; sel = 0; render(); if (fine) q.focus() },
  style: d => { S.style = d.v; dirty = true; render() }, tab: d => { S.tab = +d.i; render() }, wall: d => { S.wall = d.n; dirty = true; keep(render) }, peek: hide,
  export: () => { const n = S.wall; go(null); exportImage(n, null, `export ${n} ${fine ? '2560x1440' : '1280x720'}`); render() },
  hour: d => PAGES.weather.at(+d.i), deltodo: d => { S.todos.splice(+d.i, 1); render() }, plug: d => { S.plug = d.n; render() },
  inst: () => { const P = S.perm[S.plug]; P.on = !P.on; if (P.on) for (const x of PLUGINS.find(p => p.id === S.plug).perms) P[x[0]] = true; render() },
  theme: d => { S.theme = d.n; look(); render() }, usemine: () => { if (C && !C.get('mine', 1)) return; S.wall = 'mine'; dirty = true; hide() }, reset: () => { S.src = STARTER; delete S.p.mine; render() },
  lifego: () => { life.on = !life.on; render() }, lifestep: () => { life.on = false; life.step(); render() }, lifenew: () => { life.fresh(); life.show() },
};
const keep = f => { const y = $('body').scrollTop; const old = new Map([...document.querySelectorAll('.walls canvas')].map(c => [c.dataset.n, c])); f(); document.querySelectorAll('.walls canvas').forEach(c => { const o = old.get(c.dataset.n); if (o && o.dataset.n !== 'mine' && !thumbsPending.has(c.dataset.n)) { c.getContext('2d').drawImage(o, 0, 0); thumbs = thumbs.filter(t => t !== c) } }); $('body').scrollTop = y };
const thumbsPending = { has: n => pendingBefore.includes(n) }; let pendingBefore = [];
function look() {
  const t = THEMES[S.theme], st = root.style; for (const [k, v] of [['--bg', t.bg], ['--sf', t.surface], ['--fg', t.fg], ['--dim', t.dim], ['--ac', t.accent], ['--on', t.bg], ['color-scheme', t.light ? 'light' : 'dark']]) st.setProperty(k, v);
  root.toggleAttribute('data-light', !!t.light); dirty = true;
}
document.addEventListener('click', e => {
  const b = e.target.closest('[data-a]'); if (b) { pendingBefore = thumbs.map(t => t.dataset.n); return ACT[b.dataset.a](b.dataset) }
  const r = e.target.closest('[data-row]'); if (r) pick(rows[+r.dataset.row]);
});
document.addEventListener('mousemove', e => { const r = e.target.closest?.('[data-row]'); if (r && +r.dataset.row !== sel) { sel = +r.dataset.row; document.querySelectorAll('[data-row]').forEach((x, i) => x.setAttribute('aria-selected', i === sel)) } });
document.addEventListener('input', e => {
  const t = e.target, d = t.dataset;
  if (t === q) { sel = 0; hi = -1; render() }
  else if (t.id === 'src') { S.src = t.value; PAGES.edit.sliders(); if (S.wall === 'mine') dirty = true }
  else if (d.p) { const v = +t.value; if (d.p === 'hour') { S.hour = v; clearTimeout(PAGES.wallpaper.w); PAGES.wallpaper.w = setTimeout(() => { if (S.page === 'wallpaper' && C) thumbs = [...document.querySelectorAll('.walls canvas')] }, 350) } else { const n = S.page === 'edit' ? 'mine' : S.wall; (S.p[n] ??= {})[d.p] = v } $('o-' + d.p).textContent = d.p === 'hour' ? clock(v) : +v.toFixed(2); dirty = true }
});
document.addEventListener('change', e => {
  const d = e.target.dataset; if (d.t) { const t = S.todos[+d.t]; t.done = e.target.checked; setTimeout(render, 250) }
  if (d.s === 'move') { S.move = e.target.checked; dirty = true } if (d.s === 'perm') S.perm[S.plug][e.target.id.slice(5)] = e.target.checked;
});
document.addEventListener('submit', e => { e.preventDefault(); if (e.target.id === 'bar') pick(rows[sel]); if (e.target.id === 'add') { const v = $('newtodo').value.trim(); if (v) { S.todos.unshift({ t: v, due: $('due').value }); render(); $('newtodo').focus() } } });
document.addEventListener('keydown', e => {
  if (e.ctrlKey && e.code === 'Space') { e.preventDefault(); return S.open ? hide() : show() }
  if (!S.open || e.ctrlKey || e.altKey || e.metaKey) return;
  const field = /INPUT|TEXTAREA|SELECT/.test(e.target.tagName);
  if (e.key === 'Escape') { e.preventDefault(); if (S.page) return ACT.back(); if (q.value) { q.value = ''; return render() } return hide() }
  if (S.page) {
    if (!field) PAGES[S.page].key?.(e);
    const b = e.target, d = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -2, ArrowDown: 2 }[e.key];
    if (d && !e.defaultPrevented && b.tagName === 'BUTTON') {          // arrows move through any group of buttons
      const L = [...b.parentElement.children].filter(x => x.dataset.a === b.dataset.a), n = L.filter(x => x.offsetTop === L[0].offsetTop).length;
      const to = L[L.indexOf(b) + (Math.abs(d) === 1 ? d : Math.sign(d) * n)]; if (to) { to.focus(); e.preventDefault() }
    }
    return;
  }
  if (e.target === q) {
    const s = q.value.trim(), d = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (d && s && hi < 0) { sel = (sel + d + rows.length) % rows.length; drawRows(); e.preventDefault() }
    else if (d) { hi = Math.max(-1, Math.min(hist.length - 1, hi - d)); q.value = hist[hi] || ''; sel = 0; render(); e.preventDefault() }
    else if (e.key === 'Tab' && s && !e.shiftKey && rows[sel] && !rows[sel].web) { q.value = rows[sel].run || rows[sel].n; sel = 0; render(); e.preventDefault() }
  } else if (!field && e.key.length === 1 && e.key !== ' ') q.focus();
});
setInterval(() => document.querySelectorAll('[data-end]').forEach(el => { const l = el.dataset.end - Date.now(), s = Math.ceil(l / 1000); if (l <= 0) return !S.page && !q.value && render(); el.textContent = Math.floor(s / 60) + ':' + pad(s % 60) }), 250);
addEventListener('resize', () => { dirty = true; if (S.page === 'life') life.fit() });
still.addEventListener('change', () => { S.move = !still.matches; life.on = S.move; dirty = true; render() });

$('try').innerHTML = [['type', 'fi'], ['cmd', 'wallpaper'], ['cmd', 'weather'], ['type', '12 * 7.5'], ['cmd', 'shader edit'], ['cmd', 'plugin'], ['cmd', 'todo'], ['cmd', 'life'], ['cmd', 'theme'], ['cmd', 'help']].map(([a, c]) => `<button data-a="${a}" data-c="${c}">${c}</button>`).join('');
S.move = !still.matches; if (!fine) S.style = 'panel';
const start = d => { if (d?.S) S = { ...S, ...d.S }; look(); render(); if (fine && !S.page && S.open) q.focus(); requestAnimationFrame(frame) };
self.claude?.hot?.snapshot?.(() => ({ S })); self.claude?.hot?.ready ? self.claude.hot.ready(start) : start(self.claude?.hot?.data);
}
