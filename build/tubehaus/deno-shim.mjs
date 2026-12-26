// The few Deno APIs tubehaus's SABR helper uses, on bun (preloaded with --preload).
import fs from "node:fs";
import fsp from "node:fs/promises";
const path = (p) => (p instanceof URL ? Bun.fileURLToPath(p) : String(p));
class File {
  constructor(fd) { this.fd = fd; this.pos = 0; }
  async seek(at, _whence) { this.pos = at; return at; }
  async write(b) { const { bytesWritten } = await this.fd.write(b, 0, b.length, this.pos); this.pos += bytesWritten; return bytesWritten; }
  async read(b) { const { bytesRead } = await this.fd.read(b, 0, b.length, this.pos); this.pos += bytesRead; return bytesRead || null; }
  close() { this.fd.close().catch(() => {}); }
}
// Deno.Command, as far as the helper uses it. "deno run <flags> file" starts that file on bun, with this shim again.
class Command {
  constructor(cmd, o = {}) {
    let args = o.args || [];
    if (cmd === process.execPath && args[0] === "run") {
      const [file, ...rest] = args.slice(1 + args.slice(1).findIndex((a) => !a.startsWith("-")));
      args = ["--preload", Bun.fileURLToPath(import.meta.url), file.startsWith("file:") ? Bun.fileURLToPath(file) : file, ...rest];
    }
    this.cmd = [cmd, ...args];
    this.o = o;
  }
  spawn() {
    const io = (x) => (x === "piped" ? "pipe" : x === "null" ? "ignore" : "inherit");
    const p = Bun.spawn(this.cmd, { stdin: io(this.o.stdin), stdout: io(this.o.stdout), stderr: io(this.o.stderr), windowsHide: true });
    return {
      pid: p.pid,
      stdin: this.o.stdin === "piped" ? new WritableStream({ async write(b) { p.stdin.write(b); await p.stdin.flush(); }, close: () => { p.stdin.end(); } }) : null,
      stdout: this.o.stdout === "piped" ? p.stdout : null,
      status: p.exited.then((code) => ({ success: code === 0, code })),
      kill: (sig) => p.kill(sig ?? "SIGTERM"),
    };
  }
}
globalThis.Deno = {
  build: { arch: process.arch === "arm64" ? "aarch64" : "x86_64", os: process.platform === "win32" ? "windows" : process.platform },
  Command,
  execPath: () => process.execPath,
  exit: (c) => process.exit(c),
  kill: (pid, sig) => process.kill(pid, sig),
  uid: () => process.getuid?.() ?? null,
  addSignalListener: (sig, f) => { process.on(sig, f); },
  stdin: { get readable() { return Bun.stdin.stream(); } },
  stdout: { writeSync: (b) => fs.writeSync(1, b) },
  statSync: (p) => { const s = fs.statSync(path(p)); return { isFile: s.isFile(), isDirectory: s.isDirectory(), size: s.size, mtime: s.mtime }; },
  writeTextFile: (p, s) => fsp.writeFile(path(p), s),
  // only ever asked for a free port
  listen: ({ hostname, port }) => {
    const l = Bun.listen({ hostname, port, socket: { data() {} } });
    return { addr: { hostname, port: l.port }, close: () => l.stop(true) };
  },
  env: { get: (k) => process.env[k] },
  args: process.argv.slice(2),
  SeekMode: { Start: 0, Current: 1, End: 2 },
  mkdir: (p, o) => fsp.mkdir(path(p), o),
  async *readDir(p) { for (const d of await fsp.readdir(path(p), { withFileTypes: true })) yield { name: d.name, isFile: d.isFile(), isDirectory: d.isDirectory() }; },
  remove: (p, o) => fsp.rm(path(p), { recursive: !!o?.recursive }),
  readTextFile: (p) => fsp.readFile(path(p), "utf8"),
  readTextFileSync: (p) => fs.readFileSync(path(p), "utf8"),
  writeTextFileSync: (p, s) => fs.writeFileSync(path(p), s),
  async open(p, o = {}) { return new File(await fsp.open(path(p), o.write ? (fs.existsSync(path(p)) ? "r+" : "w+") : "r")); },
  // Deno.serve(handler) | Deno.serve(opts, handler) | Deno.serve({ ...opts, handler })
  serve(opts, handler) {
    if (typeof opts === 'function') [opts, handler] = [{}, opts];
    handler = handler || opts.handler;
    const s = Bun.serve({
      hostname: opts.hostname ?? '0.0.0.0',
      port: opts.port ?? 8000,
      idleTimeout: 0,
      fetch: (req, server) => handler(req, { remoteAddr: server.requestIP(req) ?? { hostname: '127.0.0.1', port: 0 } }),
      // Deno answers a handler that throws with a 500; Bun's default page would also show the stack
      error: (e) => {
        if (opts.onError) return opts.onError(e);
        console.error('[sabr]', e?.stack || e);
        return new Response('Internal Server Error', { status: 500 });
      },
    });
    opts.onListen?.({ hostname: s.hostname, port: s.port });
    return s;
  },
};
