// Core daemon yaşam döngüsü: basit arayüz, kullanıcıdan daemon komutları istemez.
// Daemon yalnızca gerektiğinde yeniden başlatılır: binary daemon'dan yeniyse ya da
// Local LLM için gateway gerekip çalışan daemon'da yoksa / ayarları değiştiyse.
import * as cp from "child_process";
import * as fs from "fs";
import * as path from "path";
import { CoreClient, readRuntime } from "./client";
import { wantsGateway } from "./logic";

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

export interface DaemonOptions {
  home: string;
  binary: string;
  log: (line: string) => void;
  /** Son başlatılan argümanların kalıcı kaydı (gateway ayarı değişti mi?). */
  getLastArgs: () => string | undefined;
  setLastArgs: (v: string) => Thenable<void> | void;
}

export class DaemonManager {
  private readonly client: CoreClient;
  constructor(private readonly o: DaemonOptions) { this.client = new CoreClient(o.home); }

  async healthy(): Promise<boolean> {
    try { await this.client.health(); return true; } catch { return false; }
  }

  /** Çalışan daemon'ın başlangıç zamanı (ps ile); alınamazsa undefined. */
  private startedAt(pid: number): Date | undefined {
    try {
      const out = cp.execFileSync("ps", ["-o", "lstart=", "-p", String(pid)], { encoding: "utf8" }).trim();
      const d = new Date(out);
      return isNaN(d.getTime()) ? undefined : d;
    } catch { return undefined; }
  }

  /** Binary diskte daemon başladıktan sonra güncellendi mi? (eski binary ile çalışıyor) */
  private outdated(pid: number): boolean {
    if (!path.isAbsolute(this.o.binary)) { return false; }
    try {
      const built = fs.statSync(this.o.binary).mtime;
      const started = this.startedAt(pid);
      return !!started && built.getTime() > started.getTime() + 1000;
    } catch { return false; }
  }

  private async stop(): Promise<void> {
    try { await this.client.shutdown(); } catch { /* zaten kapalı olabilir */ }
    for (let i = 0; i < 40 && (await this.healthy()); i++) { await sleep(250); }
  }

  private spawn(args: string[]): void {
    fs.mkdirSync(this.o.home, { recursive: true });
    const log = fs.openSync(path.join(this.o.home, "daemon.log"), "a");
    const child = cp.spawn(this.o.binary, args, {
      detached: true, stdio: ["ignore", log, log], env: { ...process.env, QUALITYAGENT_HOME: this.o.home },
    });
    child.on("error", (e) => this.o.log(`daemon start failed: ${e.message}`));
    child.unref();
  }

  /**
   * Daemon'ı `args` ile çalışır hale getirir. Gateway gerekmiyorsa ve daemon güncel binary ile
   * çalışıyorsa dokunulmaz (hook'ların başlattığı daemon da kabul edilir).
   */
  async ensure(args: string[]): Promise<void> {
    const want = JSON.stringify(args);
    const rt = readRuntime(this.o.home);
    if (rt && (await this.healthy())) {
      const old = this.outdated(rt.pid);
      const gatewayMismatch = wantsGateway(args) && (!rt.gatewayUrl || this.o.getLastArgs() !== want);
      if (!old && !gatewayMismatch) { return; }
      this.o.log(old ? "restarting daemon: binary is newer than the running daemon" : "restarting daemon: LLM gateway settings changed");
      await this.stop();
    }
    this.o.log(`starting daemon: ${this.o.binary} ${args.join(" ")}`);
    this.spawn(args);
    for (let i = 0; i < 60; i++) {
      await sleep(250);
      if (await this.healthy()) { await this.o.setLastArgs(want); return; }
    }
    throw new Error(`QualityAgent daemon did not start (see ${path.join(this.o.home, "daemon.log")})`);
  }
}
