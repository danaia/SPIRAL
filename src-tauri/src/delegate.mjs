import { Type } from "typebox";
import { randomUUID } from "node:crypto";
import { readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";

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
  pi.on("input", (event, ctx) => {
    images = [];
    const id = /^\[SPIRAL (\d+-[0-9a-f-]{36}) from (?:user|orchestrator|builder|tester)\]\n/.exec(event.text)?.[1];
    if (!id) return;
    for (const status of ["submitting", "sent"]) {
      try {
        const mail = JSON.parse(readFileSync(join(folder, `${id}.${status}`), "utf8"));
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

  let configuredChecks;
  try { configuredChecks = JSON.parse(readFileSync(join(folder, "..", "check-config.json"), "utf8")).ids; } catch {}
  const reviewing = sender === "tester" && configuredChecks?.length;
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
        const repair_assignment = JSON.parse(readFileSync(join(folder, "verification-assignment.json"), "utf8"));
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
          const assignment = JSON.parse(readFileSync(join(folder, "verification-assignment.json"), "utf8"));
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
        const verified_assignment = JSON.parse(readFileSync(join(folder, "verification-assignment.json"), "utf8"));
        return queue(folder, { sender, recipient: "orchestrator", message, verified_assignment });
      },
    });
  }
}
