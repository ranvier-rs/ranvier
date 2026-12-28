# Rules of behavior

What Ranvier promises, one rule a line, in one file for each area:

- A rule is a row of a table. Its first cell is the number: three letters for the area and three digits.
- The name of a test starts with the number of the rule it checks: `run_001_…` checks `RUN-001`.
  `cargo xtask check` fails if a rule has no test, or a test names a rule that does not exist.
- A number is never used again. A rule that is dropped is deleted; the history of the file keeps it.
