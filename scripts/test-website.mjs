import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { setTimeout as delay } from "node:timers/promises";
import workflow from "../src-tauri/src/workflow.mjs";

test("live website survives verification and repeated launches until closed", async t => {
  const cwd = mkdtempSync(join(tmpdir(), "spiral website "));
  const state = join(cwd, "website");
  const opened = join(cwd, "opened");
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  // Capture browser requests without opening a window on either supported OS.
  const script = readFileSync(new URL("../src-tauri/src/website.sh", import.meta.url), "utf8")
    .replace(/open_website\(\) \{[^}]+\}/, 'open_website() { echo "$1" >> opened; }');
  const args = ["-c", script, "spiral-website", state];
  writeFileSync(join(cwd, "start.sh"), String.raw`
echo start >> starts
printf 'Local: http://127.0.0.1:\033[1m54321\033[0m/\n'
exec sleep 30
`);
  process.env.SPIRAL_MAIL = join(cwd, "mail");
  process.env.SPIRAL_WEBSITE = state;
  process.env.SPIRAL_ROLE = "tester";
  const hooks = {};
  workflow({ on(name, fn) { hooks[name] = fn; } });
  const guard = command => hooks.tool_call({toolName: "bash", input: {command}});
  assert.equal(guard("bash ./start.sh"), undefined);

  const child = spawn("bash", args, {cwd});
  const done = once(child, "exit");
  t.after(() => child.kill());
  const url = "http://127.0.0.1:54321";
  for (let i = 0; i < 100; i++) {
    try { if (readFileSync(opened, "utf8").trim() === url) break; } catch {}
    await delay(20);
  }
  assert.equal(readFileSync(state, "utf8").trim(), child.pid + " " + url);
  assert.ok(hooks.before_agent_start({systemPrompt: ""}).systemPrompt.includes(url));
  for (const cmd of ["./start.sh", "timeout 5 bash ./start.sh", "fuser -k 54321/tcp", "kill $(lsof -ti:54321)"]) {
    assert.equal(guard(cmd)?.block, true, cmd);
  }
  for (const cmd of ["node verify.mjs", "bash -n ./start.sh", "cat start.sh", "curl " + url]) {
    assert.equal(guard(cmd), undefined, cmd);
  }
  execFileSync("bash", args, {cwd, timeout: 2000});
  assert.equal(readFileSync(opened, "utf8"), url + "\n" + url + "\n");
  assert.equal(readFileSync(join(cwd, "starts"), "utf8"), "start\n");
  child.kill();
  await done;
  assert.equal(guard("./start.sh"), undefined);
  writeFileSync(join(cwd, "start.sh"), "echo restarted >> starts\n");
  execFileSync("bash", args, {cwd, timeout: 2000});
  assert.equal(readFileSync(join(cwd, "starts"), "utf8"), "start\nrestarted\n");
});
