import { Type } from "typebox";
import { randomUUID } from "node:crypto";
import { renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const routes = {
  orchestrator: ["builder"],
  builder: ["tester", "orchestrator"],
  tester: ["builder", "orchestrator"],
};

export default function register(pi) {
  const sender = process.env.SPIRAL_ROLE;
  const folder = process.env.SPIRAL_MAIL;
  const recipients = routes[sender];
  if (!folder || !recipients) return;

  pi.registerTool({
    name: "delegate",
    label: "Delegate",
    description: "Queue a concise handoff for another role. Call this alone after completing your work to end your turn.",
    parameters: Type.Object({
      recipient: Type.Union(recipients.map(role => Type.Literal(role))),
      message: Type.String({ minLength: 1, maxLength: 12000 }),
    }),
    async execute(_id, { recipient, message }) {
      const path = join(folder, `${Date.now()}-${randomUUID()}`);
      writeFileSync(path + ".tmp", JSON.stringify({ sender, recipient, message }), { mode: 0o600 });
      renameSync(path + ".tmp", path + ".json");
      return { content: [{ type: "text", text: "Handoff queued." }], details: {}, terminate: true };
    },
  });
}
