import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, readFileSync, writeFileSync, readdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import { homedir, tmpdir } from "node:os";
import { createRequire } from "node:module";
import { pathToFileURL } from "node:url";

// Pi provides TypeBox at runtime. Resolve it from the same installation.
const runtime = process.env.SPIRAL_PI_RUNTIME || join(homedir(), ".local/share/spiral-runtime");
const typebox = createRequire(join(runtime,"package.json")).resolve("typebox");
const source = readFileSync(new URL("../src-tauri/src/delegate.mjs",import.meta.url),"utf8")
  .replace('"typebox"', JSON.stringify(pathToFileURL(typebox).href));
const {default: register, observedTest} = await import("data:text/javascript;base64," + Buffer.from(source).toString("base64"));

test("capture only one test in the exact project", () => {
  const root = process.cwd();
  for (const test of ["node verify.mjs","npx vite build","npm run build","pytest"]) {
    for (const dir of [root, '"'+root+'"', "'"+root+"'"]) {
      assert.equal(observedTest("cd "+dir+" && "+test+" 2>&1", root),test);
    }
  }
  for (const cmd of ["cd / && npm test","npm test || true","npm test | cat","npm test; echo ok","npm test && true","npm test > out","npm test\ntrue","npm test $(true)"]) {
    assert.equal(observedTest(cmd,root),"");
  }
});

test("blocked, failed, successful and stale reports through Pi callbacks", async t => {
  const root = mkdtempSync(join(tmpdir(),"spiral verification "));
  t.after(()=>rmSync(root,{recursive:true,force:true}));
  const mail = join(root,"mail"), checks = join(root,"checks");
  mkdirSync(mail); mkdirSync(checks);
  process.env.SPIRAL_MAIL = mail;
  process.env.SPIRAL_ROLE = "tester";
  writeFileSync(join(root,"check-config.json"),JSON.stringify({automatic:true,project:root,ids:[]}));
  const marker = join(mail,"verification-assignment.json");
  writeFileSync(marker,'"one"');
  const handlers = {}, tools = {};
  register({on(name,fn){(handlers[name]??=[]).push(fn)},registerTool(tool){tools[tool.name]=tool}});
  const invoke = async (name, data) => {
    for(const fn of handlers[name]) {
      const answer = await fn({toolCallId:"test",toolName:"bash",...data});
      if(answer?.block) return answer;
    }
  };
  const report = () => tools.report_verification.execute("",{message:"passed"});
  const observations = [];
  const timer = setInterval(()=>{
    for(const file of readdirSync(checks).filter(name=>name.endsWith(".request"))) {
      const path = join(checks,file);
      const {observation} = JSON.parse(readFileSync(path));
      rmSync(path);
      if(observation) observations.push(observation);
      const result = !observation ? {Ok:"a".repeat(64)} : observation.passed ? {Ok:"pass"} : {Err:"failed"};
      writeFileSync(path.replace(/\.request$/,".response"),JSON.stringify(result));
    }
  },10);
  t.after(()=>clearInterval(timer));
  assert.equal((await invoke("tool_call",{input:{command:'pkill -f "vite --host"'}})).block,true);
  await assert.rejects(report,/blocked/);
  for (const failed of [true,false]) {
    const command = failed ? "node verify.mjs" : 'cd "' + root + '" && node verify.mjs';
    await invoke("tool_call",{input:{command}});
    await invoke("tool_result",{isError:failed,content:[{type:"text",text:failed?"fail":"ok"}]});
    if(failed) await assert.rejects(report,/blocked/);
  }
  assert.equal(observations.length,2);
  assert.equal(observations[0].test_key,observations[1].test_key);
  assert.equal((await report()).terminate,true);
  writeFileSync(marker,'"two"');
  await assert.rejects(report,/blocked/);
  const id = "300-12345678-1234-1234-1234-123456789abc";
  writeFileSync(join(mail,id+".sent"),JSON.stringify({sender:"user",recipient:"tester"}));
  await invoke("input",{text:"[SPIRAL "+id+" from user]\nUpdate launcher"});
  await assert.rejects(report,/fresh handoff/);
  await tools.delegate.execute("",{recipient:"builder",message:"Update launcher"});
  const forwarded = readdirSync(mail).filter(f=>f.endsWith(".json")).map(f=>JSON.parse(readFileSync(join(mail,f)))).find(m=>m.recipient==="builder");
  assert.equal(forwarded.repair_assignment,id);
  assert.equal(forwarded.verified_assignment,undefined);
});
