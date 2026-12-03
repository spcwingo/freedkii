# Reading `DKII.exe`

`DKII.exe` is where the original's simulation constants and trigger semantics
live, and it is the one artifact the level files cannot explain on their own.
This note records how to open it on a normal Linux box, because the obvious
route — an agent's Ghidra MCP session — fails for a reason that looks like a
Ghidra problem and is not one.

## The timeout is the client, not Ghidra

A first analysis of the 2.9 MB portable executable takes about **70 seconds**
here, with Ghidra 12.2 on OpenJDK 25. Through an MCP session whose tool-call
deadline is shorter than that, the call fails with `-32001: Request timed out`
while the analyser keeps working in the background, so every later call times
out too and the session looks permanently broken.

Ghidra's own limits are not the problem and can be raised:

```
ghidra.startup_timeout_ms       330000 -> 1800000     waits for auto-analysis
ghidra.decompile_timeout_seconds  (unset) -> 600      per-function decompile
```

(`inspect_analysis_settings` reports both, `update_analysis_settings` sets them.)

### What the host's deadline actually is

Measured through the same MCP connection this note was written from, with the
server's own idle guard raised so nothing but the client could end the call:

| call | result |
| --- | --- |
| `capture_process_scenario` on `sleep 30` | returns, 30 220 ms |
| the same call on `sleep 75` | `MCP error -32001: Request timed out` |

So 30 seconds fits and 75 does not. The mechanism is visible in the host binary
(`~/.config/manicode/freebuff`, a 139 MB Bun single-file executable):

* It embeds `@modelcontextprotocol/sdk`, and `-32001` is that SDK's
  `ErrorCode.RequestTimeout`, raised when a request outlives its deadline.
* The SDK's default is compiled in: `var tk$=60000;` used as
  `let T=$?.timeout??tk$`.
* No call site in the host passes `timeout`, and there is no environment
  variable or settings key for it — `~/.config/manicode/settings.json` holds only
  model, theme and ad flags. The MCP server list is not local either: it is
  injected by the hosted agent template
  (`sessionState/.../agentTemplates/<name>/mcpServers`), which is where `rea`
  comes from.

The budget is therefore **60 seconds per tool call** and cannot be raised from
the outside. Editing `tk$=60000` in that binary is not a fix worth having: the
embedded JavaScript is kept for stack traces while execution uses compiled
bytecode, and any local patch is lost at the next update. The realistic options
are to stay inside the minute (below), or to ask the host to expose a per-server
`timeout` — the SDK already accepts one per request.

### Working inside the minute

The CLI has no such deadline, and a checkpoint directory makes the 70-second
analysis happen **once**; every later command loads the saved program in about a
second, which is also what the MCP server then does:

```sh
export REA_GHIDRA_CHECKPOINT_DIR=/tmp/rea-ckpt
export REA_GHIDRA_STARTUP_TIMEOUT_MS=1800000

cd "/path/to/Dungeon Keeper 2"
rea inspect DKII.exe --json          # ~70 s, writes the checkpoint
rea search DKII.exe "Objective" --json
rea decompile DKII.exe 0x50e540 --json
rea xrefs DKII.exe 0x6964b8 --json
rea read-bytes DKII.exe 0x691e80 --length 512 --json
```

`scripts/warm-ghidra.sh DKII.exe` does the first step and finds `rea` by itself,
so an MCP `open_binary` afterwards is immediate instead of racing the deadline.

The checkpoint is keyed by the executable's SHA-256
(`93e826a142f677ef5120699feddb0572799d93399167ef1d05ec4b48a8b2a342`), so a
different build simply analyses once more. Annotations and C type definitions
written through the CLI persist in that directory too, which is where names for
the recovered structures belong.

## What that already settles

* **The loader.** `FUN_004ffa60` reads the level pair and hands the trigger and
  thing layers to the callbacks set immediately before each load; the path
  templates are `%sMaps\<name>Triggers.kld` at `0x6964b8` and
  `%sMaps\<name>Things.kld` at `0x6964a4`.
* **The trigger record sizes.** `0x5152d0` allocates the trigger tables in
  20-byte rows, and the layer's three callbacks copy 32-byte, 44-byte (`0x515400`)
  and 40-byte (`0x515450`) records — the same shapes FreeDKII reads from
  `Triggers.kld`.
* **`ObjectiveActionPointId`.** The per-level state dump at `0x691f80` names it
  directly after `NumberOfThingsInHand`, reading it as a **byte at `+0x1be`**,
  before `HeartPlugRemoved`, `DungeonHeartIsInvulne[rable]`, `Ally:`,
  `CreaturesKilled:` and `ObjectiveTextId`. So the original does keep **one**
  action point per level state and calls it the objective's — the missing half
  of conditions 62/69. What is still unproven is that those two conditions read
  it: that needs the condition switch itself, not a field name.
* **The import table** (12 DLLs, 229 imports): `weanetr.dll` (a sealed
  `MLDPlay` DirectPlay wrapper), `KERNEL32`, `USER32`, `ADVAPI32`, `ole32`,
  `DDRAW`, `WINMM`, `QMIXER` (FMOD's mixer), `WSOCK32` (ordinals only),
  `DSOUND`, `GDI32`, `DINPUT`. Audio is FMOD 3 and DirectSound, not Miles;
  playback of the `.sdt` MPEG waves through FFmpeg stays a faithful stand-in.

## Still open

Conditions 62/69 (`AP Tag Part Of`, `AP Tag All Of`) and action 22 (`Terrain`)
each need one function read end to end. The route that works: find the reader of
`Level+0x6388` (the condition array) by searching its displacement
`88630000`, then decompile the switch it feeds. Ghidra shows the field access as
`+ 0x6388` in pseudocode, so the offsets in this note are enough to navigate.
