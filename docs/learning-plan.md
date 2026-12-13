# SPIRAL learning plan

The LEARN conversation proposed scope filtering before ranking, bounded local recall, independent verification, and measurement of actual task outcomes. SPIRAL implements these in its existing SQLite graph. Learning changes the evidence offered to future agents. Model weights stay unchanged.

## Implemented sequence

1. **Record attempts.** Each assignment links a user task and run to the normalized problem, approach and outcome. The assignment key prevents replay from adding credit. Preserve existing matching lesson IDs and their review status. Keep differently ordered approaches separate. Earlier history remains available without inventing attempt counts.
2. **Decide whether to change anything.** Require a current Builder assignment and either a check failure or a Tester-supplied discrepancy. A discrepancy is a claim requiring revalidation. Infrastructure errors alone do not demonstrate a defect. Suppress repeated repair handoffs and unsolicited changes after verification. A new user task starts a fresh budget.
3. **Request a second opinion.** On the second failed assignment, use the saved guidance model at most once. Never grant the advisor tools or treat its reply as a lesson. Capture the decision and result in the timeline. Preserve independent verification and project review.
4. **Rank within scope.** Order matches by term overlap, user ratings, distinct verified tasks minus distinct failed tasks in the last 90 days, then recency. A repeated lookup has no weight. A task can contribute to both counts if the same approach fails and subsequently passes. Only exact normalized problem and approach matches reinforce the same record. Different wording may fragment evidence. The project can recall a short failure linked to a subsequent verified correction within the token budget. Peer projects only receive explicitly approved wording.
5. **Inspect the result.** Project totals are current across runs. Task links follow the replay position. First pass counts completed tasks with no prior recorded repair attempt. After repair counts completed tasks with one or more such attempts. These figures exclude unfinished tasks and do not estimate a success rate.

## Next evaluation

Freeze a held-out set for each of Vue/Flask and Rust/Vulkan before collecting training examples. Keep evaluation projects separate from learning projects. Compare the same initial worktree, checks, time and tool budgets across local runs with recall off, recall on, recall plus guidance, and a standalone frontier model. Freeze the lesson set within an evaluation round. Repeat each case and report task counts, independent pass rate including timeouts, first-pass rate, repairs, time to verification, tokens and advisor calls by domain. Review failures and rerun after promoting new lessons on separate development tasks.

Keep plain-English recall until an alternative saves at least 20% median memory tokens without reducing pass rates or increasing repairs in either pilot. Treat any cross-scope private recall as a release blocker. Synthetic index timings measure retrieval performance only. A claim of domain superiority requires held-out comparisons with uncertainty estimates.
