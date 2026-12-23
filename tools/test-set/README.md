# Test set tools

They compare models on the same jobs, and turn marked jobs into training files. They need only Python, and GLASSROOM doesn't run them. Its own quote check (`quotes.rs`) is a port of the sketch here, and **Import** on the Test Set page takes `jobs-seed1.jsonl`.

| File | What it does |
|---|---|
| `make_jobs.py`, `jobs-seed1.jsonl` | Makes 12 invented test jobs. The same seed gives the same jobs |
| `check_answers.py` | Says without AI whether an answer to one of them is right |
| `blind_pairs.py` | Turns an export of the test set into a page with two unnamed answers per job, then applies the rule for switching. Jobs marked for training are left out. The page was never opened in a browser |
| `convert.py` | Turns the jobs marked "For training" in an export into training files. Its copy of the fixed instructions must match `runner/mod.rs`; `test_pairs.py` compares them |
| `quote_check_sketch.py` | Looks up quoted lines in a file |
| `test_checker.py`, `test_pairs.py` | Test the first three |
