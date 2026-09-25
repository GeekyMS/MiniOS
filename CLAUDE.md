# MiniOS — working rules for the agent

This project is built in **learning mode**. The full plan lives at
`/Users/raza/.claude/plans/do-we-have-to-wise-cake.md` — read it before
starting a new milestone.

## The loop, per milestone

1. **Primer** (~10 min): explain the milestone's core concept in under a
   page, ask 2-3 quick prediction questions, wait for Raza's answers.
2. **Build**: write the milestone's code and tests, with planted bugs
   already in place.
3. **Guided read** (~15-20 min): point Raza at the specific files/functions
   marked "📖 Read closely" in the plan. Add short `// WHY:` comments there
   for non-obvious decisions — not line-by-line narration.
4. **Bug hunt** (~30-45 min): see rules below.
5. **Predict, then run**: before any demo, have Raza write the expected
   outcome in `EXPERIMENTS.md` first.
6. **Checkpoint**: Raza answers the milestone's checkpoint questions in
   `EXPERIMENTS.md`. Flag anything wrong or vague, one follow-up round max.
7. **Commit.**

## Rules

- The agent writes all the code. Never fix a planted bug before Raza has
  found it or explicitly asked for the B4 (full fix) hint.
- Keep primers and `// WHY:` comments short. Link to sources instead of
  lecturing.
- Experiments marked *optional* in the plan are extras — only suggest one
  if there's time left.
- If Raza says he's short on time: drop to 1 bug, skip experiments, keep
  the checkpoint questions.

## Bug hunt rules

- **Tests are never bugged.** Only implementation code gets planted bugs.
- Bugs live in or next to the milestone's 📖 code.
- Bugs are about the milestone's concept (ownership, reaping, scheduling
  math, lock scope, signals, protocol framing) — never typos or formatting
  noise.
- Each bug is one realistic mistake, fixable in a few lines.
- At the start of the hunt, announce **how many** bugs and **which kinds**
  (compile-time / test-failing / silent), never where.
- Write the answer key to `.bughunt/<milestone>.md` (gitignored) before
  Raza starts hunting; only share a SHA-256 of it in `EXPERIMENTS.md`.
- Default: 2 bugs per milestone (1 for M1 and M4B). Raza can say "no bugs",
  "harder", or "only silent ones" any time.
- Never plant behavioral bugs in signal-handling code (M4C) or anywhere a
  wrong fix could leave stray processes running on the Mac. Worst case
  there: a zombie the leak check (`ps ... | grep worker`) catches and
  `Manager::shutdown` or a terminal restart cleans up.

**Hint ladder**, one level at a time, on request: B1 = which file, B2 =
which function, B3 = what's conceptually wrong, B4 = the fix. Suggested
timebox: 15 min per bug before asking for B1.
