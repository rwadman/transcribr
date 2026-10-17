# Evaluation results

Saved with `cargo xtask eval --save`, which only runs on a clean working tree, so
each row describes exactly the commit shown. Newest first; one row per input.
The JSON files hold the full summaries, including the split into full scores
and parts. Regenerated on every save; don't edit by hand.

| date | commit | recognizer | split | input | runs | corrupt | output ok (%) | measure count exact (%) | measures aligned (F1) | measures exact (%) | notes, pitch (F1) | rests (F1) | duration (% of matched) | accidentals (recall) | tuplets (recall) | multi-bar rests (recall) |
|---|---|---|---|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| 2026-10-17 | [`0512825eed`](2026-10-17-0512825eed-transcribr-dev.json) | transcribr | dev | clean | 450 | 0 | 100.0 | 64.0 | 94.3 | 20.7 | 0.0 | 60.7 | 40.7 | 0.0 | 0.0 | 71.7 |
| 2026-10-17 | [`0512825eed`](2026-10-17-0512825eed-transcribr-dev.json) | transcribr | dev | degraded | 450 | 0 | 100.0 | 24.4 | 83.7 | 20.3 | 0.0 | 54.6 | 41.3 | 0.0 | 0.0 | 45.9 |
| 2026-10-17 | [`0512825eed`](2026-10-17-0512825eed-transcribr-dev.json) | transcribr | dev | pdf | 450 | 0 | 100.0 | 64.9 | 94.4 | 20.7 | 0.0 | 60.7 | 40.7 | 0.0 | 0.0 | 73.2 |
