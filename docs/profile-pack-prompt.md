# Prompt for generating a SPIRAL profile pack

Create a ZIP file that I can import through **Run profiles → Skills → Manage** in SPIRAL. Ask me for the project type, expected tools, and required acceptance checks only if they are missing from my brief.

Use a descriptive ZIP filename. Put the following UTF-8 Markdown files directly at the ZIP root, with no enclosing folder:

- `AGENTS.md` is required. State the project's scope, conventions, and rules for evidence and blockers.
- `.spiral/roles/orchestrator.md`, `.spiral/roles/builder.md`, and `.spiral/roles/tester.md` are optional. Add short instructions specific to each role.
- `.spiral/HANDOFF.md` is optional. Specify the evidence to pass between roles, including task ID, checks, results, and blockers.
- `.spiral/MVP-ACCEPTANCE.md` is optional. List observable acceptance criteria for each stage. Distinguish build checks from runtime verification.
- `.spiral/SKILLS.md` is optional. Index any skill files and explain when to read them.
- `.spiral/skills/<name>/SKILL.md` files are optional. Use letters, digits, hyphens, or underscores for `<name>`. Write focused instructions to read only when relevant.

SPIRAL sends the shared documents and the current role's instructions to that role. Roles can read relevant skill files on demand. Keep the shared instructions short enough to combine with other profiles.

Use SPIRAL's existing roles and tools. The Orchestrator assigns the task to the Builder using `delegate`. The Builder implements it and delegates verification to the Tester. The Tester independently runs the requested checks and calls `report_verification` only when all required checks pass. Each tool takes a `message`, and `delegate` also takes a `recipient`. A successful standalone handoff ends the turn. The Builder and Tester can send blockers to the Orchestrator, and the Tester can send actionable failures to the Builder.

Keep the archive at or below 2 MiB and 256 entries, each document at or below 16 KiB, and the total Markdown at or below 128 KiB. Combined shared and role instructions must fit within SPIRAL's 32 KiB limit per role, including headings and document paths. Use relative ZIP paths and include only the documented Markdown files. Omit symlinks, credentials, scripts, binaries, and generated build output.

Check that `AGENTS.md` is present at the root and nonempty, then return the actual ZIP file with a short list of its contents.

Include this project completion requirement in AGENTS.md: The builder must finish each project by creating or updating a project-root start.sh that launches the finished project from its work folder using Bash. Preserve existing launcher behavior. The tester must verify the script starts the project before reporting success, and the orchestrator must include this check in the acceptance criteria.
