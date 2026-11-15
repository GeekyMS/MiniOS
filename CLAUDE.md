# MiniOS — working rules for the agent

This project runs on the **architect track**: Raza makes the architectural
decisions, the agent writes all the code. Raza does not code.

The current plan lives at
`/Users/raza/.claude/plans/ok-so-ive-separated-vectorized-flamingo.md` —
read it before starting a new milestone. (The older
`do-we-have-to-wise-cake.md` plan no longer exists.)

## The loop, per milestone

1. **Decision brief**: list the open architectural decisions for the
   milestone, each with the realistic options and their tradeoffs, and a
   recommendation. Keep it short. Wait for Raza's decisions.
2. **Record**: write each decision (what, why, rejected alternatives) to
   `DECISIONS.md`, one entry per decision, before building.
3. **Build**: write the code and tests to match the recorded decisions. If
   something comes up that the decisions don't cover, stop and ask instead
   of picking silently.
4. **Demo**: run it and show Raza the result.
5. **Commit.**

No primers, no prediction questions, no checkpoint questions, no guided
read. Keep `// WHY:` comments short and only where a decision is
non-obvious.

## Rules

- The agent writes all the code.
- Decisions Raza hasn't made stay blank. Don't fill them in on his behalf,
  except where he explicitly delegates ("choose whoever is best"), and then
  say what was picked and why.
- Keep the core portable to a kernel later: no clock reads, threads, I/O or
  `std::process` inside the scheduler core. The outer driver supplies time
  and events as arguments.

## Bug hunt (on command only)

Bug hunts are **off by default**. Nothing gets planted while the project is
being built. Once everything works, Raza can ask for a hunt at any time.

- **Tests are never bugged.** Only implementation code gets planted bugs.
- Bugs are about the concept of the code they live in (ownership, reaping,
  scheduling math, lock scope, signals, protocol framing) — never typos or
  formatting noise.
- Each bug is one realistic mistake, fixable in a few lines.
- At the start of the hunt, announce **how many** bugs and **which kinds**
  (compile-time / test-failing / silent), never where. Default is 2. Raza
  can say "harder" or "only silent ones".
- Write the answer key to `.bughunt/<name>.md` (gitignored) before he starts
  hunting; share only its SHA-256 in `EXPERIMENTS.md`.
- Raza finds the bug; the agent applies the fix. Never fix a planted bug
  before he has found it or asked for the B4 hint.
- Never plant behavioral bugs in signal-handling code or anywhere a wrong
  fix could leave stray processes running on the Mac. Worst case there: a
  zombie the leak check (`ps ... | grep worker`) catches and
  `Manager::shutdown` or a terminal restart cleans up.

**Hint ladder**, one level at a time, on request: B1 = which file, B2 =
which function, B3 = what's conceptually wrong, B4 = the fix. Suggested
timebox: 15 min per bug before asking for B1.
