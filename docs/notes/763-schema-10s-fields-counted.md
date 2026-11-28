# §763. Schema 10's fields, counted (2026-11-28)

Schema 10 is frozen (§734): a state's id comes from its content, a
field at its default is left out when written, and the reader fills
it in. Two things could go wrong with no test failing, and an outside
review found both.

**A default could change.** `defaults-at-10.json` held what serde
writes of each default, so every field left out at its default was
missing from it: Output sharpen, a mask's Detail, Grain, and white
balance, a repair's seed, and about twenty more. Changing one would
have given every old state another picture under the same id.

**A field could be added with no decision.** A new field left out at
its default changes no golden. A build without it reads the file,
ignores the key, and drops it from every state on the next write,
ids kept.

**The census** (`sparse/census.rs`, tests only) closes both.

- Every struct a state holds is taken apart whole, with no `..`, and
  every enum matched with no catch-all arm, so a new field or variant
  does not compile until it is entered.
- `fixtures/filled-at-10.txt` holds, for every field, what the reader
  fills when the key is absent, found by taking each key out of a
  written state and reading it back. The whole state is compared, so
  a reader that ties one field to another's absence is held too
  (a profile's tone curve to its look table, for one). Each enum's
  variants are listed.
- A changed line fails with what to do: a changed default is a schema
  bump; a line that only a reader could change is not.
- A path in neither the fixture nor `LATER` fails. `LATER` gives a
  field or variant added after 10 its feature level, above 10, and
  holds its default as the fixture holds the others. That table is
  where the feature levels of the sidecar's floors meet the fields:
  adding one is the field's name where the compiler points, a value
  in the test edits, and its `LATER` line.

The fixture cannot be written again: its writer goes through the same
gate as the other goldens, shut at the cut.

**Left.** `LATER` is not yet checked against the feature-level table,
which has not landed.
