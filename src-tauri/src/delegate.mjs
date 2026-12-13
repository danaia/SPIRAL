import { Type } from "typebox";
import { createHash, randomUUID } from "node:crypto";
import { realpathSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const commandPattern = /^(?:npm (?:test|run (?:test|build|check|lint))|(?:yarn|pnpm|bun) (?:run )?(?:test|build|check|lint)|cargo (?:test|check|build|clippy)|swift (?:test|build)|go test|dotnet test|make (?:check|test)|(?:npx )?(?:playwright test|vitest run|jest|vite build)|pytest|python(?:3)? -m (?:unittest|pytest)|(?:node|python3?|bash|sh) (?:[\w.\/-]+\/)?(?:test|verify|check|smoke)[\w.-]*\.(?:[cm]?js|py|sh))(?=\s|$)/;

// Only unwrap a literal change to this project and stderr merging. Never
// execute a second command or accept shell constructs that mask an exit code.
export function observedTest(input, project) {
  let command = input.trim();
  if (/[\r\n`$]/.test(command)) return "";
  const prefix = /^cd[ \t]+(?:--[ \t]+)?(?:'([^']+)'|"([^"\\]+)"|(\/[-\w./]+))[ \t]*&&[ \t]*/.exec(command);
  if (prefix) {
    const dir = prefix[1] || prefix[2] || prefix[3];
    if (!dir.startsWith("/") || !project) return "";
    try { if (realpathSync(dir) !== realpathSync(project)) return ""; }
    catch { return ""; }
    command = command.slice(prefix[0].length);
  }
  command = command.replace(/[ \t]+2>&1$/, "");
  return commandPattern.test(command) && !/[;&|<>\\#]/.test(command) ? command : "";
}

const routes = {
  orchestrator: ["builder"],
  builder: ["tester", "orchestrator"],
  tester: ["builder", "orchestrator"],
};

function queue(folder, mail) {
  const path = join(folder, `${Date.now()}-${randomUUID()}`);
  writeFileSync(path + ".tmp", JSON.stringify(mail), { mode: 0o600 });
  renameSync(path + ".tmp", path + ".json");
  return { content: [{ type: "text", text: "Handoff queued." }], details: {}, terminate: true };
}

export default function register(pi) {
  const sender = process.env.SPIRAL_ROLE;
  const folder = process.env.SPIRAL_MAIL;
  const recipients = routes[sender];
  if (!folder || !recipients) return;

  const liveBlender = process.env.SPIRAL_LIVE_BLENDER === "1";
  let editedBlender = false;
  let inspectedBlender = false;
  if (liveBlender) {
    pi.on("before_agent_start", () => {
      editedBlender = false;
      inspectedBlender = false;
    });
    pi.on("tool_result", event => {
      if (event.isError) return;
      if (event.toolName === "blender_execute_code") editedBlender = true;
      if (event.toolName === "blender_scene_info") inspectedBlender = true;
    });
  }

  let images = [];
  let directRequest;
  pi.on("input", (event, ctx) => {
    images = [];
    directRequest = undefined;
    const id = /^\[SPIRAL (\d+-[0-9a-f-]{36}) from (?:user|orchestrator|builder|tester)\]\n/.exec(event.text)?.[1];
    if (!id) return;
    for (const status of ["submitting", "sent"]) {
      try {
        const mail = JSON.parse(readFileSync(join(folder, `${id}.${status}`), "utf8"));
        if (sender === "tester" && mail.sender === "user" && mail.recipient === "tester") directRequest = id;
        images = (mail.images ?? []).slice(0, 4).filter(image =>
          /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(image.id)
          && ["image/png", "image/jpeg", "image/webp"].includes(image.mime_type)
        );
        break;
      } catch (error) {
        if (error.code !== "ENOENT") throw error;
      }
    }
    if (!images.length) return;
    if (!ctx.model?.input?.includes("image")) {
      return {
        action: "transform",
        text: `${event.text}\n\nReference images were supplied. This role uses a text-only model, so use the sending agent's written findings.`,
      };
    }
    const content = images.map(image => ({
      type: "image",
      mimeType: image.mime_type,
      data: readFileSync(join(folder, "..", "images", image.id)).toString("base64"),
    }));
    return {
      action: "transform",
      text: `${event.text}\n\nReference images: ${images.map(image => image.name).join(", ")}. Include any relevant visual findings in your handoff.`,
      images: [...(event.images ?? []), ...content],
    };
  });

  let config;
  try { config = JSON.parse(readFileSync(join(folder, "..", "check-config.json"), "utf8")); } catch {}
  const configuredChecks = config?.ids;
  pi.on("tool_call", event => {
    if (event.toolName === "bash" && /\b(?:pkill|killall)\b/.test(event.input?.command || "")) {
      return { block: true, reason: "Stop only the process you started using its PID. Do not stop servers by name." };
    }
  });
  const automatic = sender === "tester" && config?.automatic;
  const reviewing = sender === "tester" && (automatic || configuredChecks?.length);
  const assignmentId = () => JSON.parse(readFileSync(join(folder, "verification-assignment.json"), "utf8"));
  const checks = new Map();
  const pending = new Map();
  let lastAssignment;
  let captureError = "";
  if (automatic) {
    // Observe actual Pi tool calls. Never replay a shell command supplied by an agent.
    async function capture(assignment, observation) {
      const path = join(folder, "..", "checks", randomUUID());
      writeFileSync(path + ".tmp", JSON.stringify({ assignment, check_id: "tester", observation }), { mode: 0o600 });
      renameSync(path + ".tmp", path + ".request");
      const start = Date.now();
      while (Date.now() - start < 30000) {
        try {
          const result = JSON.parse(readFileSync(path + ".response", "utf8"));
          if (result.Err) throw new Error(result.Err);
          return result.Ok;
        } catch (error) {
          if (error.code !== "ENOENT") throw error;
        }
        await new Promise(resolve => setTimeout(resolve, 150));
      }
      throw new Error("SPIRAL did not finish checking project files.");
    }
    pi.on("tool_call", async event => {
      const command = event.toolName === "bash" ? observedTest(event.input?.command || "", config.project) :
        liveBlender && event.toolName === "blender_scene_info" ? "blender_scene_info" : "";
      if (!command || directRequest) return;
      try {
        const assignment = assignmentId();
        if (assignment !== lastAssignment) {
          checks.clear();
          lastAssignment = assignment;
        }
        checks.set(command, false);
        const before = await capture(assignment);
        pending.set(event.toolCallId, {assignment,command,before,start:Date.now()});
      } catch (error) { captureError = String(error); }
    });
    pi.on("tool_result", async event => {
      const call = pending.get(event.toolCallId);
      if (!call) return;
      pending.delete(event.toolCallId);
      try {
        const text = event.content.filter(item=>item.type==="text").map(item=>item.text).join(" ");
        await capture(call.assignment, {
          test_key: createHash("sha256").update(call.command).digest("hex"),
          before:call.before, passed:event.isError === false,
          elapsed_ms:Date.now()-call.start, output:call.command.slice(0,140).replaceAll("SPIRAL_RENDER", "[marker]")+" "+text.slice(-480)});
        if (lastAssignment === call.assignment) {
          checks.set(call.command, event.isError === false);
          captureError = "";
        }
      } catch (error) { captureError = String(error); }
    });
  }
  pi.registerTool({
    name: "delegate",
    label: "Delegate",
    description: "Queue a concise handoff for another role. Call this alone after completing your work to end your turn.",
    parameters: Type.Object({
      recipient: Type.Union(recipients.map(role => Type.Literal(role))),
      message: Type.String({ minLength: 1, maxLength: 12000 }),
      ...(reviewing ? { gap: Type.Optional(Type.Object({
        criterion: Type.String({minLength: 1, maxLength: 160}),
        observed: Type.String({minLength: 1, maxLength: 180}),
        expected: Type.String({minLength: 1, maxLength: 180}),
      }, {description: "Required for a repair without a failed approved check. Cite a requested criterion and a reproducible discrepancy."})) } : {}),
    }),
    async execute(_id, { recipient, message, gap }) {
      if (reviewing && recipient === "builder") {
        const repair_assignment = directRequest ?? assignmentId();
        return queue(folder, {sender, recipient, message, images, gap, repair_assignment});
      }
      if (liveBlender && sender === "builder" && recipient === "tester" && !editedBlender) {
        throw new Error("Apply the requested edit to the live scene using blender_execute_code before handing it to the tester.");
      }
      return queue(folder, { sender, recipient, message, images });
    },
  });

  if (sender === "tester") {
    const checkDirectory = join(folder, "..", "checks");

    if (configuredChecks?.length) {
      pi.registerTool({
        name: "run_project_check",
        label: "Run project check",
        description: "Ask SPIRAL to execute an approved project check and capture its exit status and source fingerprint.",
        parameters: Type.Object({ check_id: Type.Union(configuredChecks.map(id => Type.Literal(id))) }),
        async execute(_id, { check_id }, signal) {
          if (directRequest) throw new Error("Delegate this new request to Builder before running approved checks.");
          const assignment = assignmentId();
          const file = join(checkDirectory, randomUUID());
          writeFileSync(file + ".tmp", JSON.stringify({ assignment, check_id }), { mode: 0o600 });
          renameSync(file + ".tmp", file + ".request");
          const start = Date.now();
          while (!signal?.aborted && Date.now() - start < 75_000) {
            try {
              const receipt = JSON.parse(readFileSync(file + ".response", "utf8"));
              return { content: [{ type: "text", text: receipt.Ok ?? `Check failed: ${receipt.Err}` }], details: { passed: receipt.Ok !== undefined } };
            } catch (error) {
              if (error.code !== "ENOENT") throw error;
            }
            await new Promise(resolve => setTimeout(resolve, 200));
          }
          throw new Error("SPIRAL did not return a check result before the request ended.");
        },
      });
    }
    pi.registerTool({
      name: "report_verification",
      label: "Report verification",
      description: "Mark the builder's assignment verified after all requested checks pass. Include the checks and their results. Call this alone to end your turn.",
      parameters: Type.Object({ message: Type.String({ minLength: 1, maxLength: 12000 }) }),
      async execute(_id, { message }) {
        if (liveBlender && !inspectedBlender) {
          throw new Error("Inspect the live Blender scene using blender_scene_info before reporting verification.");
        }
        if (reviewing && directRequest) throw new Error("This is a new request. Delegate it to Builder for a fresh handoff before reporting verification.");
        const verified_assignment = assignmentId();
        if (automatic && (lastAssignment !== verified_assignment || !checks.size || pending.size || [...checks.values()].includes(false))) {
          throw new Error("Verification blocked. Run exactly node verify.mjs (if present) or npm run build in the project working directory. No pipes or chaining. Retry every failed check, or delegate the failure to builder. Missing or failed: " + [...checks].filter(([,ok])=>!ok).map(([cmd])=>cmd).join(", ") + "  " + captureError);
        }
        return queue(folder, { sender, recipient: "orchestrator", message, verified_assignment });
      },
    });
  }
}
