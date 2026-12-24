# Learned parts, effects and the IR

Read this when you change learn holes, training, effects, tasks, circuits or the mid-level IR. The rules in the root `AGENTS.md` still apply.

Learned parts, effects and the IR follow one rule: they lower to existing
constructs (no new executable-core primitive) and grant no equality,
approximation, rewrite or profitability authority. Learn holes are admitted
only on an error path or behind `ensures ... else` (docs/learnable-holes.md);
training and relaxed training keep only exact objective improvements, circuit
fitting only proposes edits, and gated edits apply only on exact improvement;
snapshots equal trace replays (docs/learn-rows.md, docs/relaxed-meanings.md). Effect replies enter only
through generated accept queries and task results equal sequential execution
(docs/effect-tasks.md). Circuits keep their exhaustive reference check and IR
passes preserve order, laziness and effects (docs/circuit-target.md,
docs/mid-level-ir.md). Feature details live in those docs and their tests.
