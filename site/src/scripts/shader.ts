// Draws the launcher's shaders with WebGL 2, with the same inputs as crates/shader/src/renderer.rs. Never more than is seen: it stops outside of the
// window and in a hidden tab, keeps to the frames that the shader asks for, and draws fewer dots when the computer is slow.
export interface Look { params?: Record<string, number>; hour?: number | null }
type Program = { program: WebGLProgram; uniforms: Map<string, [WebGLUniformLocation, number]>; fps: number; animated: boolean };

const VERTEX = '#version 300 es\nin vec2 a;void main(){gl_Position=vec4(a,0.,1.);}';
const COLOURS = ['bg', 'surface', 'fg', 'dim', 'accent', 'good', 'warn', 'error', 'info'];
const rgb = (hex: string) => [1, 3, 5].map(i => parseInt(hex.slice(i, i + 2), 16) / 255);
export const still = matchMedia('(prefers-reduced-motion: reduce)');
const saving = () => (navigator as { connection?: { saveData?: boolean } }).connection?.saveData === true;

export class Wallpaper {
	private gl: WebGL2RenderingContext | null = null;
	private vertex: WebGLShader | null = null;
	private ready = new Map<string, Program>();
	private now: Program | null = null;
	private look: Look = {};
	private seen = false;
	private paused = false;
	private timer = 0;
	private clock = 0;          // seconds that the shader has been moving
	private last = 0;
	private scale = 1;
	private slow = 0;
	private dirty = true;
	private pointer = { x: -1, y: -1, at: -1e9, down: 0 };
	private wanted = '';
	/** Called when it starts or stops moving. */
	onchange = () => {};

	constructor(private canvas: HTMLCanvasElement, private most = 1.3e6) {
		new IntersectionObserver(e => { this.seen = e[e.length - 1].isIntersecting; this.wake(); }).observe(canvas);
		new ResizeObserver(() => this.redraw()).observe(canvas);
		document.addEventListener('visibilitychange', () => this.wake());
		still.addEventListener('change', () => { this.redraw(); this.onchange(); });
		matchMedia('(prefers-color-scheme: light)').addEventListener('change', () => this.redraw());
		addEventListener('themechange', () => this.redraw());
		canvas.addEventListener('webglcontextlost', e => { e.preventDefault(); this.gl = null; this.now = null; this.ready.clear(); canvas.classList.remove('drawn'); });
		canvas.addEventListener('webglcontextrestored', () => { if (this.wanted) void this.show(this.wanted, this.look); });
		const touch = (e: PointerEvent) => {
			const box = canvas.getBoundingClientRect();
			this.pointer = { x: (e.clientX - box.x) / box.width, y: (e.clientY - box.y) / box.height, at: performance.now(), down: e.buttons ? 1 : 0 };
		};
		canvas.addEventListener('pointermove', touch); canvas.addEventListener('pointerdown', touch);
	}

	/** Whether it moves, as far as the reader is concerned. */
	get moving() { return !!this.now?.animated && !this.paused && !still.matches; }
	get animated() { return !!this.now?.animated && !still.matches; }
	/** Whether the picture depends on this value. The driver leaves out what makes no difference. */
	uses(name: string) { return !!this.now?.uniforms.has(name); }
	pause(on: boolean) { this.paused = on; this.last = 0; this.wake(); this.onchange(); }
	set(look: Look) { this.look = look; this.redraw(); }
	redraw() { this.dirty = true; this.wake(); }

	/** Gets a shader and shows it once it is ready. The one before stays until then. False: this browser can't, or the file isn't there. */
	async show(id: string, look: Look = {}): Promise<boolean> {
		this.wanted = id;
		if (saving() || !this.start()) return false;
		try {
			let p = this.ready.get(id);
			if (!p) {
				const answer = await fetch(`${import.meta.env.BASE_URL.replace(/\/$/, '')}/shaders/${id}.frag`);
				if (!answer.ok) return false;
				p = await this.compile(await answer.text());
				this.ready.set(id, p);
			}
			if (this.wanted !== id) return true;
			this.now = p; this.look = look; this.clock = 14; this.last = 0; this.scale = 1; this.slow = 0;
			this.redraw(); this.onchange();
			return true;
		} catch (e) { console.warn(`The shader ${id} can't be drawn here:`, e); return false; }
	}
	off() { this.wanted = ''; this.now = null; clearTimeout(this.timer); this.canvas.classList.remove('drawn'); this.onchange(); }

	private start(): boolean {
		if (this.gl) return true;
		const gl = this.gl = this.canvas.getContext('webgl2', { antialias: false, alpha: false, powerPreference: 'low-power' });
		if (!gl) return false;
		this.vertex = gl.createShader(gl.VERTEX_SHADER)!;
		gl.shaderSource(this.vertex, VERTEX); gl.compileShader(this.vertex);
		gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
		gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
		gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
		// Instead of a page of text and a photo: nothing.
		gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
		gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4));
		gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
		return true;
	}

	private async compile(source: string): Promise<Program> {
		const gl = this.gl!, shader = gl.createShader(gl.FRAGMENT_SHADER)!, program = gl.createProgram()!;
		gl.shaderSource(shader, source); gl.compileShader(shader);
		gl.attachShader(program, this.vertex!); gl.attachShader(program, shader);
		gl.bindAttribLocation(program, 0, 'a'); gl.linkProgram(program);
		// With this extension the driver compiles beside the page, which stays usable.
		const beside = gl.getExtension('KHR_parallel_shader_compile');
		while (beside && !gl.isContextLost() && !gl.getProgramParameter(program, beside.COMPLETION_STATUS_KHR)) await new Promise(r => setTimeout(r, 30));
		if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error(gl.getShaderInfoLog(shader) || 'it did not compile');
		const uniforms = new Map<string, [WebGLUniformLocation, number]>();
		for (let i = gl.getProgramParameter(program, gl.ACTIVE_UNIFORMS) - 1; i >= 0; i--) {
			const u = gl.getActiveUniform(program, i)!;
			uniforms.set(u.name, [gl.getUniformLocation(program, u.name)!, u.type]);
		}
		return { program, uniforms, fps: +(/@fps (\d+)/.exec(source)?.[1] ?? 30), animated: uniforms.has('time') };
	}

	private wake() {
		clearTimeout(this.timer);
		if (this.now && this.seen && !document.hidden) this.timer = window.setTimeout(() => requestAnimationFrame(t => this.frame(t)), 0);
		else this.last = 0;
	}

	private frame(at: number) {
		const p = this.now, gl = this.gl;
		if (!p || !gl || !this.seen || document.hidden) return;
		if (this.moving) this.clock += this.last ? Math.min(0.25, (at - this.last) / 1000) : 0;
		if (!this.moving && !this.dirty) return;
		const began = performance.now();
		this.draw(p, gl);
		this.dirty = false; this.last = at;
		this.canvas.classList.add('drawn');
		if (!this.moving) return;
		// How long the picture really took, once in a while: fewer dots when it is too much, and no movement when even that doesn't help.
		if (Math.round(this.clock * p.fps) % 15 === 0) {
			gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4));
			const took = performance.now() - began;
			if (took > 400 / p.fps && this.scale > 0.36) this.scale *= 0.7;
			else if (took > 150 && ++this.slow > 2) { this.pause(true); return; }
		}
		clearTimeout(this.timer);
		this.timer = window.setTimeout(() => requestAnimationFrame(t => this.frame(t)), Math.max(0, 1000 / p.fps - 8));
	}

	private draw(p: Program, gl: WebGL2RenderingContext) {
		const box = this.canvas.getBoundingClientRect(), dots = Math.min(devicePixelRatio || 1, 2);
		const fits = Math.min(1, Math.sqrt(this.most / Math.max(1, box.width * dots * box.height * dots))) * dots * this.scale;
		const w = Math.max(1, Math.round(box.width * fits)), h = Math.max(1, Math.round(box.height * fits));
		if (this.canvas.width !== w || this.canvas.height !== h) { this.canvas.width = w; this.canvas.height = h; }
		const set = (name: string, ...v: number[]) => {
			const u = p.uniforms.get(name);
			if (!u) return;
			if (u[1] === gl.INT || u[1] === gl.BOOL) gl.uniform1i(u[0], v[0]);
			else if (u[1] === gl.FLOAT) gl.uniform1f(u[0], v[0]);
			else if (u[1] === gl.FLOAT_VEC2) gl.uniform2f(u[0], v[0], v[1]);
			else if (u[1] === gl.FLOAT_VEC4) gl.uniform4f(u[0], v[0], v[1], v[2], v[3]);
		};
		const css = getComputedStyle(document.documentElement), d = new Date(), hour = this.look.hour;
		gl.useProgram(p.program); gl.viewport(0, 0, w, h);
		set('sk_height', h); set('resolution', w, h); set('photoSize', 1, 1); set('cell', h / 60, h / 30);
		set('time', this.clock); set('wallpaper', 1); set('dark', css.getPropertyValue('--light').trim() === '1' ? 0 : 1);
		const age = (performance.now() - this.pointer.at) / 1000, near = age < 60;
		set('touch', near ? this.pointer.x * w : -1, near ? this.pointer.y * h : -1); set('touchAge', near ? age : 99); set('pressed', this.pointer.down);
		set('date', d.getFullYear(), d.getMonth() + 1, d.getDate(), hour == null ? d.getHours() * 3600 + d.getMinutes() * 60 + d.getSeconds() : hour * 3600);
		for (const name of COLOURS) { const [r, g, b] = rgb(css.getPropertyValue(`--${name}`).trim()); set(name, r, g, b, 1); if (name === 'info') set('link', r, g, b, 1); }
		for (const [name, v] of Object.entries(this.look.params ?? {})) set(name, v);
		const [r, g, b] = rgb(css.getPropertyValue('--bg').trim());
		gl.clearColor(r, g, b, 1); gl.clear(gl.COLOR_BUFFER_BIT);
		gl.enable(gl.BLEND); gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
		gl.drawArrays(gl.TRIANGLES, 0, 3);
	}
}
