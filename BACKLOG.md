# Backlog

Forward-looking work, ordered by expected value and risk. This is an operating
list, not a changelog. Keep it short enough that the next useful change is obvious.

## P4 — Larger Research/Production Tracks

Do these only when the goal explicitly needs them. They are useful directions, not
near-term cleanup.

| Item | Why it matters | Effort |
| --- | --- | --- |
| **Headless video export** | A native `wgpu` renderer could run the arrangement timeline into an offscreen texture and write a PNG/TIFF sequence for ffmpeg, avoiding real-time browser capture. | L |
| **Stems + MIDI/automation export** | For a deliberately produced music release, export note events, automation curves, and per-layer stems for a DAW. The current one-command WAV/MP4 path is enough for normal production. | M |
| **Gas-model realism** | A density/mean-velocity pass could support star formation, merger gas, or truer sticky gas. Start with one extra tiled `O(N²)` aggregate pass before considering spatial hashing. | L |
| **Approximate gravity for 100k+ bodies** | A GPU LBVH/Barnes-Hut tree could move past the all-pairs `O(N²)` ceiling, but it trades away exact every-pair gravity and likely only wins above roughly 100k bodies. Validate every step against `examples/headless.rs`. | XL |

## Not Active

These are intentionally out of the active backlog unless the product goal changes.

| Candidate | Decision |
| --- | --- |
| **Tree gravity in the browser solver** | Keep only as a research track. Compare any prototype against `examples/headless.rs` and `simulation::reference` before changing production. |

## Definition of Done

- The verification gate passes (see [AGENTS § Verification](AGENTS.md#verification)); the pre-commit hook enforces it.
- Docs describing affected behaviour are updated to match.
- For user-visible changes: pushed, CI green, and smoke-tested on the live site.
