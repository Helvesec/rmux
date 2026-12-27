# R5-B population and attempt accounting

`scripts/bench/bench_unix.py` uses this frozen population of 33 operation IDs
and 10 public IDs. The screen population remains eight operations and the
zellij population ten. Unsupported combinations have no expected attempts;
unavailable optional tools remain explicit in `unavailable_tools`.

The existing CLI, iteration count, operation recipes, setup, measured arguments,
timers and cleanup implementations are preserved. `qualification.verify_source`
checks the ID/function mapping and the frozen AST of each existing recipe and
helper. Five batch factories register their existing cleanup with the sampler
so an interrupted pair can retire the other tool's open fixture. The operation
bodies themselves remain unchanged, and cancellation never executes another
measurement.

Before sampling, the artifact records a fresh run ID, selected population and
complete expected schedule. Each identity includes the run, operation, tool,
pair, position within the pair, global sequence and attempt number one. For
each ID, RMUX/tmux order alternates AB/BA. The first order also alternates by
the ID's position in the full population, even when a subset is selected.
Even iteration counts are exactly balanced; odd counts differ by one. No extra
iteration is introduced to balance the default count of 15. Other tools keep
their original operation mappings and follow the pair in deterministic order.

The collector atomically writes `complete=false` and a running attempt before
calling an operation. It checkpoints the returned value or exception, including
nonzero status, timeout and any additional cleanup cause. Interrupted processes
leave readable intent and prior results; a hard exit can leave a running attempt,
which the gate rejects. These are process-interruption guarantees, not claims
of persistence through a host power loss.

There is one attempt per planned identity and no automatic retry. On the first
sampling error, remaining identities stay in `unattempted`, cancellation runs
outside all measured operations, the partial artifact is preserved and the
collector raises. Completion requires the exact expected set, order and
cardinality, one successful finite result for every identity, matching metric
samples, and no sampling or cancellation error. A saved artifact can be checked
again with `qualification.validate_artifact`; its `complete` flag is not trusted.
Explicit `sampling_finished` and `cleanup_finished` receipts are required too:
a partial checkpoint with every sample still fails until finalization completes.
Success keeps each recipe's existing semantics, including screen's intentionally
unchecked listing status. Propagated child errors are retained; this accounting
gate does not add the real postconditions still missing from those recipes.
Full JSON checkpoints run outside operation timing. Their workload effects must
still be considered when a later performance campaign is qualified.

Run the finite synthetic controls on a new evidence directory:

```sh
python3 -B benches/perf/qualification/test_accounting.py /private/new-evidence
```

The controls exercise the real collector with fake operations, own finite Python
children and injected outcomes. They preserve a successful 168-attempt artifact
(two iterations across all supported tool/ID combinations) and rejected artifacts
for nonzero status, timeout, partial writes, interruption, missing results,
duplicate/unknown identities, retry, order and cancellation faults. The portable
sampler branch is exercised without launching a product.

These outputs are synthetic and provide no performance evidence. R5-B does not
prove real postconditions for all 33 recipes, installed release/helper identity,
R6 observation, thermal conditions, p99/paired confidence intervals or a complete
performance campaign. Existing labels retain their original meaning: an
`attached` split recipe alone does not prove an attached terminal client, and
the inherited `round_trip` label does not establish application delivery latency.

## Reading the published population

`qualification.population()` checks the historical Git blob and the sealed
R2 proof. Each published AST revision activates only when its exact commit
is an ancestor of `HEAD`. A squashed public history can have both objects
locally and still fail this check. The public archive payload supplies
comparison data only.

Run `python3 -B scripts/test_public_clone_population.py` from the repository
root. The probe checks ancestry separately with `git merge-base --is-ancestor`.

* A missing population blob requires the exact refusal
  `invalid population archive: historical Git size differs or is unavailable`.
* With verified bytes and proof, a published revision outside the history
  requires a `QualificationError` naming the affected pins. For both revisions
  the diagnostic ends with
  `(pin commits outside HEAD ancestry: relative_or_string, screen_cleanup)`.
  A different projection, a missing proof or a Git error fails the probe.
* With both ancestors present, qualification must succeed and match the
  public schema, 33 operations, 10 public IDs and tool mappings.

A passing refusal check leaves qualification unavailable. The previous
checkout alias requires the sealed digest and the integer byte count
`7773`. Both historical and current reads reject `7773.0`.

## Prospective `session_v2` payload captures

The frozen Linux `session` returns after `new-session`, before terminal payload
consumption is established. Historical `capture_pane_5000_lines` (visible 80x24)
and `capture_pane_200x50_scrollback_10k` (history 200x50) can therefore time an
incomplete buffer. Historical observations cannot be assumed comparable to a
ready buffer, and more repetitions do not repair that setup defect. The original
recipes, AST pins, population and validator remain unchanged; the validator must
continue rejecting a readiness change inside the original `session`.

`scripts/bench/session_v2.py` supplies exactly two separately named operations:
`capture_pane_5000_lines_session_v2` and
`capture_pane_200x50_scrollback_10k_session_v2`. On Linux they validate the declared
payload and wait for its full final marker in a visible capture before timing.
This wait is identical for rmux and tmux and is outside the unchanged capture
timer. Payload, geometry, measured capture arguments and fixture cleanup retain
their old meaning. Darwin retains the existing producer acknowledgement; other
Unix systems retain their prior setup behavior. No native claim for those
platforms follows from the Linux tests.

This separate module is an opt-in scenario definition, outside the public
33-cell collector. It does not revise historical IDs, canonical provenance,
admission or published p50 values. A short A/B compares rmux and tmux using these
new recipes only, with equal counts, alternating AB/BA order, fresh private
fixtures, exact binary identities, and retained raw attempts including failures.
Use this comparison to diagnose setup problems before collecting benchmarks.

Targeted portable checks (no product processes):

```sh
python3 -B tests/bench_session_v2_spec.py
```

These checks reproduce the historical missing-readiness failure before the
versioned wait, exercise both payloads/products and failure cleanup, and prove
that the old source guard still refuses a mutation of the frozen `session`.
A real run must use the qualified binaries, scrub inherited multiplexing
variables, put every command behind a private `-S`, and preserve the exact
schedule, commands, readiness captures, durations and cleanup results.
These checks alone do not establish performance differences.
