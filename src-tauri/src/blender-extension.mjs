import { spawn } from "node:child_process";
import { Type } from "typebox";

function callBridge(command, name, args, signal) {
  return new Promise((resolve, reject) => {
    const child = spawn(command, ["--blender-mcp"], {
      stdio: ["pipe", "pipe", "pipe"],
      timeout: 100_000,
      signal,
    });
    let output = "";
    let diagnostics = "";
    child.on("error", reject);
    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    child.stdout.on("data", chunk => { output += chunk; });
    child.stderr.on("data", chunk => { diagnostics += chunk; });
    child.stdin.on("error", reject);
    child.on("close", code => {
      if (code !== 0) {
        reject(new Error(diagnostics.trim() || "Blender MCP bridge did not finish."));
        return;
      }
      try {
        const reply = output.trim().split("\n").map(line => JSON.parse(line)).find(line => line.id === 2);
        if (!reply?.result) throw new Error(reply?.error?.message || "Blender MCP returned no result.");
        return resolve({ content: reply.result.content, isError: reply.result.isError, details: {} });
      } catch (error) {
        reject(error);
      }
    });
    const requests = [
      { id: 1, method: "initialize", params: {protocolVersion: "2025-06-18", capabilities: {}, clientInfo: {name: "SPIRAL", version: "0.1.0"}} },
      { method: "notifications/initialized" },
      { id: 2, method: "tools/call", params: { name, arguments: args } },
    ];
    child.stdin.end(requests.map(request => JSON.stringify({jsonrpc: "2.0", ...request})).join("\n") + "\n");
  });
}

export default function register(pi) {
  const command = process.env.SPIRAL_BLENDER_BRIDGE;
  const role = process.env.SPIRAL_ROLE;
  if (!command || !["builder", "tester"].includes(role)) return;
  pi.registerTool({
    name: "blender_scene_info",
    label: "Inspect Blender scene",
    description: "Read the currently open Blender scene, including object names, types, locations, dimensions and visibility.",
    parameters: Type.Object({}),
    execute: (_id, args, signal) => callBridge(command, "get_scene_info", args, signal),
  });
  if (role === "builder") {
    pi.registerTool({
      name: "blender_execute_code",
      label: "Edit live Blender scene",
      description: "Run Python with bpy in the currently open Blender scene to make the requested edits. Set result to a small JSON-serializable dictionary. Preserve unrelated objects.",
      parameters: Type.Object({ code: Type.String({ minLength: 1, maxLength: 48_000 }) }),
      execute: (_id, args, signal) => callBridge(command, "execute_blender_code", args, signal),
    });
  }
}
