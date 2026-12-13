// Run outside the agent workspace. Only model IDs or the answer leave this process.
import { spawn } from "node:child_process";
import { pathToFileURL } from "node:url";
import { resolve } from "node:path";
import { readFileSync } from "node:fs";

process.umask(0o077);
const provider = "openai-codex";
const signal = AbortSignal.timeout(175_000);
const input = JSON.parse(readFileSync(0, "utf8"));
const [sdk] = process.argv.slice(1);

function openBrowser(address) {
  const url = new URL(address);
  if (url.origin !== "https://auth.openai.com" || url.username || url.password) throw Error();
  const browser = spawn(process.platform === "darwin" ? "/usr/bin/open" : "xdg-open",
    [url.href], { stdio: "ignore" });
  browser.on("error", () => process.exit(2));
  browser.on("exit", code => { if (code !== 0) process.exit(2); });
}

async function main() {
  const { ModelRuntime } = await import(pathToFileURL(sdk).href);
  const runtime = await ModelRuntime.create({
    authPath: resolve("auth.json"), modelsStorePath: resolve("catalog.json"),
    // A null modelsPath makes Pi ignore modelsStorePath and lose new IDs
    // between the catalog process and the separate advice process.
    modelsPath: resolve("guidance-models.json"), allowModelNetwork: false,
  });
  if (input.action === "logout") {
    await runtime.logout(provider);
    return { ids: [], refreshed: false };
  }
  if (input.action === "login") {
    await runtime.login(provider, "oauth", {
      signal,
      notify(event) { if (event.type === "auth_url") openBrowser(event.url); },
      async prompt(prompt) {
        if (prompt.type === "select" && prompt.options.some(option => option.id === "browser")) return "browser";
        // Pi races manual input against the loopback callback. Accept only the callback.
        return new Promise((_, reject) => {
          const stop = prompt.signal ? AbortSignal.any([prompt.signal, signal]) : signal;
          stop.throwIfAborted();
          stop.addEventListener("abort", () => reject(Error()), { once: true });
        });
      },
    });
  }
  if (!(await runtime.listCredentials()).some(c => c.providerId === provider && c.type === "oauth")) {
    return { ids: [], refreshed: false };
  }
  if (input.action !== "advise") {
    let refreshed = false;
    try {
      const result = await runtime.refresh({
        providers: [provider], allowNetwork: true, force: true, signal: AbortSignal.timeout(6000),
      });
      refreshed = !result.aborted && result.errors.size === 0;
    } catch {
      // Keep the last usable catalog when the provider cannot be reached.
    }
    const ids = [...new Set((await runtime.getAvailable(provider)).map(m => m.id))];
    return { ids, refreshed };
  }
  const models = await runtime.getAvailable(provider);
  const model = models.find(m => m.id === input.model);
  if (!model) throw Error();
  const reply = await runtime.completeSimple(model, {
    systemPrompt: input.instructions,
    messages: [{ role: "user", content: JSON.stringify(input.context), timestamp: Date.now() }],
  }, { maxTokens: 1200, signal: AbortSignal.timeout(32000) });
  if (["error", "aborted"].includes(reply.stopReason)) throw Error();
  return reply.content.filter(c => c.type === "text").map(c => c.text).join(" ").slice(0, 4000);
}

try {
  const output = await main();
  process.stdout.write(JSON.stringify(output), () => process.exit(0));
} catch {
  // Provider errors can include sensitive callback parameters.
  process.exit(1);
}
