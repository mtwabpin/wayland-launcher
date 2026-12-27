import type { APIRoute } from 'astro';
import { readFileSync } from 'node:fs';
import wallpapers from '../../data/wallpapers.json';

/** The launcher's shaders as they are, with the licence in each file. */
export const getStaticPaths = () => wallpapers.filter(w => !w.photo).map(w => ({ params: { name: w.id } }));
export const GET: APIRoute = ({ params }) =>
	new Response(readFileSync(`${process.cwd()}/../crates/shader/shaders/${params.name}.frag`, 'utf8'), { headers: { 'Content-Type': 'text/plain; charset=utf-8' } });
