# Reversing `DKII.exe` with headless Ghidra

The REA MCP server's Ghidra bridge times out on this machine: `binary_session`
answers, but every query that touches the program (`read_bytes`,
`list_segments`, `search_strings`) returns `MCP error -32001`. Ghidra itself is
installed at `/opt/ghidra`, so the analysis is driven directly instead. This is
the recipe the notes in `docs/reversing-dkii-exe.md` were produced with.

## Import once

```sh
mkdir -p /tmp/dkii-gproj
/opt/ghidra/support/analyzeHeadless /tmp/dkii-gproj DKII \
  -import "…/Dungeon Keeper 2/DKII.exe" \
  -scriptPath scripts/ghidra \
  -postScript Dump.java \
  -analysisTimeoutPerFile 7200
```

Analysis takes about three minutes and leaves the program in
`/tmp/dkii-gproj`. `Dump.java` writes `functions.tsv` (address, name, size) and
`strings.tsv` (address, text) to `/tmp/dkii-ghidra/dump`; pass another
directory as the first script argument to change that.

## Query without re-analysing

Always reuse the saved project with `-noanalysis`, otherwise every query pays
for the full import again:

```sh
GH="…/analyzeHeadless /tmp/dkii-gproj DKII -process DKII.exe -noanalysis -scriptPath scripts/ghidra"

# pseudocode for the function containing an address
$GH -postScript Decomp.java 0x49c4a0

# who references a function entry, a global or a string
$GH -postScript Refs.java 0x5642d0
$GH -postScript XrefStrings.java LairId

# raw bytes at a virtual address
$GH -postScript Bytes.java 0x6dd618 8

# every instruction that names a structure displacement
$GH -postScript Fields.java 0x22c
```

`Fields.java` prints one line per hit as
`offset address function operand-kind text`, where the operand kind is `op0`,
`op1`, … for the positional operand of the instruction. It skips displacements
based on `esp`/`ebp`, which are stack frames rather than structure fields, and it
accepts several offsets in one call. This is the tool to reach for when a field
has to be attributed: a flat offset sweep cannot tell an instance from its
definition, so pair the hits with the pointer field the code loads first (see
`docs/reversing-dkii-exe.md` on the room definition object).

Ghidra prints script output on stdout as `INFO  <Script>.java> …`; filter on
that prefix.

## Order that works

1. `XrefStrings.java` for an engine field label (`NextHealthGainTick`,
   `LairId`, `Health %d`, …). The labels come from the game's own debug dumps
   and name the structure you are looking for.
2. `Decomp.java` on the dump routine: every printf pairs a label with a struct
   offset, which maps the whole structure at once.
3. `awk` over `functions.tsv` to find the function containing an address found
   in the disassembly, or `Refs.java` to find the consumers of a loader and of
   a table's staging buffer.
4. `Bytes.java` for the value of a global that is set at run time and stored in
   `.data`.

`objdump` dumps (`/tmp/dkii.asm`) remain useful for a quick grep of an offset,
but they contain no data section and no references, so the table contents and
the jump tables need Ghidra.
