// The end-to-end tests' harness: each test gets its own Lūx server (the release
// binary), with a temporary database, libraries in a temporary directory, and a
// stand-in ffprobe that answers with the server's ffprobe fixtures. No real
// media, no real database.
//
// A media file's content says what the stand-in answers for it: the name of a
// fixture in server/tests/fixtures/ffprobe ("h264_aac_mp4"), or "broken" for a
// file ffprobe can't read. With " gated" after it, probing waits until the test
// calls `lux.openGate()`, so a test can watch a scan while it runs.

import { type ChildProcess, spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { test as base, expect } from "@playwright/test";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const fixtures = path.join(root, "server/tests/fixtures/ffprobe");
const binary = process.env.LUX_E2E_BINARY ?? path.join(root, "target/release/lux");

export { expect };

/** A library, as the API answers. Only what the tests read. */
export interface Library {
  id: string;
  name: string;
}

/** A scan or an audit run, as the API answers. Only what the tests read. */
export interface Job {
  id: string;
  status: string;
}

export interface Scan extends Job {
  libraries: { files: { probed: number } }[];
}

/** How the server exited: its exit code, or the signal that ended it. */
type Exit = number | NodeJS.Signals | null;

export const test = base.extend<{ lux: Lux }>({
  // A test-scoped fixture: a fresh server per test, so tests don't share state.
  // Playwright reads the fixtures a fixture needs from its first parameter,
  // which has to be a destructuring pattern, even an empty one.
  // oxlint-disable-next-line no-empty-pattern
  lux: async ({}, use, testInfo) => {
    const lux = await Lux.start();

    try {
      await use(lux);
    } finally {
      let code: Exit | undefined;

      try {
        code = await lux.stop();
        await testInfo.attach("server log", { body: lux.log(), contentType: "text/plain" });
        await testInfo.attach("ffprobe calls", { body: lux.probes(), contentType: "text/plain" });
      } finally {
        lux.remove();
      }

      // SIGTERM is how `docker stop` asks; the server should stop cleanly, and
      // within the ten seconds `docker stop` gives it.
      expect(code, "the server's exit code after SIGTERM").toBe(0);
    }
  },

  baseURL: async ({ lux }, use) => {
    await use(lux.url);
  },
});

class Lux {
  /** Where the server listens, e.g. `http://127.0.0.1:52817`. */
  readonly url: string;

  private readonly dir: string;
  private readonly gate: string;
  private readonly probeLog: string;
  private readonly child: ChildProcess;
  private readonly exited: Promise<Exit>;
  private readonly output: string[];

  static async start(): Promise<Lux> {
    const dir = mkdtempSync(path.join(tmpdir(), "lux-e2e-"));
    const gate = path.join(dir, "gate");
    const ffprobe = path.join(dir, "ffprobe");
    const probes = path.join(dir, "probes.log");

    // Written whole and closed before the server is spawned, so it can't be
    // "busy" when executed.
    writeFileSync(
      ffprobe,
      `#!/bin/sh
for path; do :; done
if [ "$1" = "-version" ]; then echo 'ffprobe version 0.0-fake'; exit 0; fi
echo "$$ started: $path" >> ${quote(probes)}
trap 'echo "$$ exited ($?): $path" >> ${quote(probes)}' EXIT
content=$(cat "$path")
case "$content" in
  *gated*) while [ ! -e ${quote(gate)} ]; do sleep 0.05; done ;;
esac
case "$content" in
  broken*) echo 'Invalid data found when processing input' >&2; exit 1 ;;
esac
cat ${quote(fixtures)}/"\${content%% *}.json"
`,
      { mode: 0o755 },
    );

    const child = spawn(binary, [], {
      env: {
        PATH: process.env.PATH,
        LUX_HOST: "127.0.0.1",
        LUX_PORT: "0",
        LUX_DATABASE_PATH: path.join(dir, "lux.db"),
        LUX_FFPROBE_PATH: ffprobe,
        LUX_PROBE_CONCURRENCY: "2",
        LUX_LOG: "warn,lux=info",
      },
      stdio: ["ignore", "pipe", "pipe"],
    });

    const output: string[] = [];
    const exited = new Promise<Exit>((resolve) =>
      child.on("exit", (code, signal) => resolve(code ?? signal)),
    );

    let started = false;
    const listening = new Promise<string>((resolve, reject) => {
      const timer = setTimeout(() => reject(failure("didn't start within 10 seconds")), 10_000);
      const failure = (why: string): Error =>
        new Error(`the Lūx server (${binary}) ${why}. Its output:\n${output.join("")}`);

      const read = (chunk: Buffer): void => {
        output.push(chunk.toString());

        // Only once the whole address is in: output arrives in chunks, and a
        // chunk can end partway through the port.
        const address = started
          ? undefined
          : output.join("").match(/listening on (http:\/\/[\d.]+:\d+)\s/)?.[1];

        if (address !== undefined) {
          started = true;
          clearTimeout(timer);
          resolve(address);
        }
      };

      child.stdout.on("data", read);
      child.stderr.on("data", read);

      child.on("error", (error) => {
        clearTimeout(timer);
        reject(failure(`couldn't be started: ${error.message}. Run \`just build\` first`));
      });

      exited.then((code) => {
        clearTimeout(timer);
        reject(failure(`exited (${code})`));
      });
    });

    let url: string;
    try {
      url = await listening;
    } catch (error) {
      // Leaves nothing behind: not a server that's slow to start, nor its files.
      if (child.pid !== undefined && child.exitCode === null && child.signalCode === null) {
        child.kill("SIGKILL");
        await exited;
      }

      rmSync(dir, { recursive: true, force: true });
      throw error;
    }

    return new Lux({ dir, gate, probes, url, child, exited, output });
  }

  private constructor({
    dir,
    gate,
    probes,
    url,
    child,
    exited,
    output,
  }: {
    dir: string;
    gate: string;
    probes: string;
    url: string;
    child: ChildProcess;
    exited: Promise<Exit>;
    output: string[];
  }) {
    this.dir = dir;
    this.gate = gate;
    this.probeLog = probes;
    this.url = url;
    this.child = child;
    this.exited = exited;
    this.output = output;
  }

  /** Lets gated probes finish. */
  openGate(): void {
    writeFileSync(this.gate, "");
  }

  /**
   * Creates a directory of media files, `{ "Dune (2021)/Dune (2021).mkv":
   * "h265_dv_hdr10_plus_truehd_7_1_eng" }`, and returns its path.
   */
  directory(name: string, files: Record<string, string> = {}): string {
    const directory = path.join(this.dir, "libraries", name);
    mkdirSync(directory, { recursive: true });

    for (const [file, content] of Object.entries(files)) {
      const filePath = path.join(directory, file);
      mkdirSync(path.dirname(filePath), { recursive: true });
      writeFileSync(filePath, content);
    }

    return directory;
  }

  /** Creates the directory and adds it as a library. */
  async addLibrary(name: string, files: Record<string, string> = {}): Promise<Library> {
    return this.api<Library>("POST", "/api/libraries", {
      name,
      path: this.directory(name, files),
      isEnabled: true,
    });
  }

  /** Scans one library, or all, and waits for the scan to finish. */
  async scan(library: Library | null = null): Promise<Scan> {
    const scan = await this.api<Scan>("POST", "/api/scans", { libraryId: library?.id ?? null });

    return this.until<Scan>(`/api/scans/${scan.id}`, (current) => current.status !== "running");
  }

  /** Runs the audits and waits for the run to finish. */
  async runAudits(): Promise<Job> {
    const run = await this.api<Job>("POST", "/api/audit-runs");

    return this.until<Job>(`/api/audit-runs/${run.id}`, (current) => current.status !== "running");
  }

  /** Asks for `resource` every 50 ms until `done` says so, for up to ten seconds. */
  async until<T>(resource: string, done: (current: T) => boolean): Promise<T> {
    const deadline = Date.now() + 10_000;

    for (;;) {
      const current = await this.api<T>("GET", resource);
      if (done(current)) return current;

      if (Date.now() > deadline)
        throw new Error(`${resource} didn't finish: ${JSON.stringify(current)}`);

      await new Promise((resolve) => setTimeout(resolve, 50));
    }
  }

  /**
   * Sends a request to the API and returns its answer's JSON, as the type the
   * caller says (unchecked: the contract tests check the shapes), or null for
   * an empty answer. Throws on an error status.
   */
  async api<T = unknown>(method: string, resource: string, body?: unknown): Promise<T> {
    const response = await fetch(this.url + resource, {
      method,
      headers: body === undefined ? {} : { "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });

    const text = await response.text();
    if (!response.ok) throw new Error(`${method} ${resource}: ${response.status} ${text}`);

    return (text ? JSON.parse(text) : null) as T;
  }

  /**
   * Stops the server the way `docker stop` does: SIGTERM, then SIGKILL after
   * ten seconds. Returns its exit code, or "SIGKILL" if it had to be killed.
   */
  async stop(): Promise<Exit> {
    if (this.child.exitCode !== null || this.child.signalCode !== null) return this.exited;

    this.child.kill("SIGTERM");

    let timer: NodeJS.Timeout | undefined;
    const late = new Promise<boolean>((resolve) => {
      timer = setTimeout(() => resolve(true), 10_000);
    });
    if (await Promise.race([this.exited.then(() => false), late])) this.child.kill("SIGKILL");
    clearTimeout(timer);

    return this.exited;
  }

  log(): string {
    return this.output.join("");
  }

  /** What the stand-in ffprobe was asked to probe, and how each call ended. */
  probes(): string {
    return existsSync(this.probeLog) ? readFileSync(this.probeLog, "utf8") : "";
  }

  remove(): void {
    rmSync(this.dir, { recursive: true, force: true });
  }
}

function quote(value: string): string {
  return `'${value.replaceAll("'", `'\\''`)}'`;
}
