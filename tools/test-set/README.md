# Test set tools

They compare models on the same jobs, and turn marked jobs into training files. They need only Python, and GLASSROOM doesn't run them. Its own quote check (`quotes.rs`) is a port of the sketch here, and **Import** on the Test Set page takes `jobs-seed1.jsonl`.

| File | What it does |
|---|---|
| `make_jobs.py`, `jobs-seed1.jsonl` | Makes 12 invented test jobs. The same seed gives the same jobs |
| `check_answers.py` | Says without AI whether an answer to one of them is right |
| `blind_pairs.py` | Turns an export of the test set into a page with two unnamed answers per job, then applies the rule for switching. Jobs marked for training are left out. The page was never opened in a browser |
| `convert.py` | Turns the jobs marked "For training" in an export into training files, each answer with the thinking that led to it, and writes the settings for the training beside them. Its copy of the fixed instructions must match `runner/mod.rs`; `test_pairs.py` compares them |
| `quote_check_sketch.py` | Looks up quoted lines in a file |
| `test_checker.py`, `test_pairs.py` | Test all but the last |

## From marked jobs to a tuned model
**Nobody has tried this with a real model yet.** The files and the names of the settings were checked against MLX-VLM's source in December 2026. A tune makes a model better at one narrow job, not smarter. Before you train, put 10 to 25 of the examples into the prompt and run the test set: that is often enough, and it works with the next model too.

1. On the Test Set page, mark jobs "For training". "Right answer" needs the whole answer, word for word. If a model got a job wrong, run it again until an answer is right and mark that one, so there is right thinking to learn from.
2. Export, then `python3 convert.py EXPORT.jsonl OUT --model qwen4 --level low` (or `--model muse`). All examples of a set think at the same level. Read what was left out and why. If several models answered, add `--only-from` with the ID of the one you train.
3. Unload everything in LM Studio. Then, with an MLX-VLM newer than 0.8.6: `python3 -m mlx_vlm.train --config OUT/train.json --model <8-bit model> --export-model-path <new folder>`. Not the 4-bit or 6-bit version you use every day: it would round most of the training away. If memory runs out, convert again with a smaller `--longest`.
4. LM Studio offers no thinking setting for such a model, so set the level in the new folder's `chat_template.jinja`. Qwen4: change `else 'high'` to `else 'low'`, in two places. Muse: change `default('xhigh', true)` to `default('low', true)`.
5. Move the folder to `~/.lmstudio/models/<your name>/`, for example as `Qwen4-35B-A3B-invoices-1`. Keep the size ("35B-A3B") in the name.
6. Run the comparing jobs on the old and the new model. Switch only if the page names a winner, and look at whether the new one still thinks.
