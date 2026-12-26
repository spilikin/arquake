# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project

ARQuake (Arcus Quake) is a modern port of the Quake engine to Rust. The command, the links and the directories are written `arquake`. It is optimized for Apple Silicon and targets macOS first. Player movement must reproduce the original QuakeWorld physics, including air steering.

**Status:** single player, coop and deathmatch run on the original QuakeC code, with sound, effects, menus, saved games and play over the local network and the internet.

## Commands

```sh
cargo run --release                              # menu; --map e1m1 starts a level, see --help
cargo run --release -- --dedicated --map e1m1    # server only; join with --join 127.0.0.1
cargo run --release -- --map start --screenshot out.png   # check rendering without a window
cargo run --release -- --press ArrowDown,Enter --screenshot out.png   # menus, after pressing buttons
cargo test --workspace                           # about 15 s, skips tests that need game data
cargo test --workspace -- --include-ignored      # also the tests on real maps
cargo test -p pmove steps_up                     # a single test, by name
cargo run --release -- --game mg3 --map map1     # with the expansion
cargo run --release -- --map e1m3 --benchmark    # drawing times at 3456x2234
macos/private-image.sh FOLDER IMAGE               # disk image with app and .arq files, never to be published
macos/bundle.sh                                  # target/macos/ARQuake.app; macos/release.sh for the signed archive
cargo clippy --workspace --all-targets
cargo fmt
```

## Crates

- `crates/pmove`: the movement code used by both server and client prediction. No dependencies and no global state. `player_move` takes the player state, one command, the physics parameters and the nearby solids. It does not split commands over 50 ms. Callers must do it, because the server runs QuakeC between the halves.
- `crates/pmove-reference`: test only. Compiles the original `pmove.c` from `Quake/` and checks that the port gives bit-identical results on random input and on real maps. Without `Quake/` it builds empty, so run it with the checkout present after any change to `pmove`.
- `crates/formats`: pak, wad, palette, BSP 29 and BSP2, `.lit` colored light, entity text, both kinds of models. `GameFiles` reads a game directory with paks, or one archive (`archive.rs`, written by `arquake --pack`), and lays an expansion over the main game (`based_on`). All offsets and indices are checked while loading, so users of a loaded `Bsp` can index freely. Its hulls plug directly into `pmove`.
- `crates/progs`: loads and interprets QuakeC programs. Knows nothing about the game. `Vm::run` returns `Step::Engine(function)` when the program calls the engine; the caller does the work and runs on, so engine functions can call QuakeC again.
- `crates/protocol`: everything between server and clients. `Link` and `Listener` are the transport, `Channel` adds reliable messages, `Connection` is the client's end, `History` compresses snapshots against the last confirmed one. Types get their format from the `wire_struct!` and `wire_enum!` macros. Raise `VERSION` when a format changes.
- `crates/internet`: the transport over the internet, with iroh. Everything async stays in its threads. `Invitation` is the link that friends get: the lasting key of the host and a pass that can be renewed. It leads to the page in `docs/`, which GitHub Pages serves from `main` and which opens the `arquake://` link. The tests run a relay and a directory on this computer.
- `crates/server`: entities, physics, monster movement, the engine functions of QuakeC and the players. `Server` is one level: `queue` hands in a player command, `tick` advances the world. `Host` runs levels for everybody who is connected. `SavedGame` holds the whole state of a level. `tests/maps.rs` runs every map with every available program, `tests/play.rs` plays (doors, lifts, combat, exits), `tests/host.rs` plays through good and bad connections.
- `crates/sound`: `Mixer` computes what is heard and knows no hardware, `Output` plays it in the thread of the sound system. `Music` decodes MP3 and Ogg Vorbis in a thread of its own.
- `crates/render`: wgpu renderer. Works in a window or offscreen. Each map is one vertex buffer. The indices of its moving parts are fixed, those of the world are rebuilt when the camera enters another BSP leaf. Everything drawn has an entry in one instance buffer; entry 0 is the world. Status bar, menus and text are `Quad`s from one picture atlas. `Frame::modern_light` adds what the original lacks: soft shadows below models (`shadow.rs`), light per pixel, relief and highlights. Without it, the picture must stay that of the original, so check both, with `--classic-light` for screenshots.
- `crates/client`: the `arquake` binary. `app.rs` is the window, `client.rs` everything else: it owns menu, settings and the current `Game`. `game.rs` turns snapshots and input into a scene, `predict.rs` moves the player ahead of the server, `entities.rs` smooths the others, `library.rs` loads the files of one campaign, `campaign.rs` knows which ones are installed. All of it runs without a window, see the tests in `client.rs`.

## Playing over a connection

Single player uses the same path as network play, over a link in memory. The host ticks every 13 ms and runs the commands of each player at that player's place among the entities. With one local player, that is exactly one command per tick. Nobody can run commands faster than time passes, except to catch up with 250 ms.

**Transport.** The game only needs a `Link` that carries datagrams up to 1100 bytes, which may get lost, repeated or overtake each other. Encryption and identity are up to the link. `crates/internet` is for friends, the UDP link in `protocol/src/udp.rs` for local networks. To add another transport, implement `Link` and `Listener` and add them to `crates/client/src/transport.rs`, the only place that names one. `memory::BadLink` simulates bad connections for tests.

**Relays.** If networks allow no direct path, iroh sends through a relay server. The public ones let about 30 KB per second pass for a host, measured in December 2026. Above that, packets arrive seconds late. A player needs 5 to 9 KB per second, so the host sends fewer snapshots when more than three are relayed.

Tests must not use the public servers: `Transport::isolated` and `Network::custom` avoid them.

Everything that arrives from the other side can be hostile: decode it with `Wire`, which checks lengths, and clean names and texts before use.

## Game programs

The server runs two kinds of `progs.dat`, told apart by the header CRC (`Dialect`): the one from the pak files (single player, monsters) and QuakeWorld's `qwprogs.dat` (deathmatch only, no monsters, used with `--deathmatch` if it lies in the game directory). Fields and globals are looked up by name, because their positions differ. The rerelease program also calls engine functions by name (`ex_...`) and prints `$qc_...` keys that `Texts` translates.

The single player program contains movement code of its own: jumping, friction in water, leaving water. The player must still move like in QuakeWorld, so the server hides the jump button from it, sets `frametime` to 0 during `PlayerPreThink` and undoes its water jump. `single_player_quakec_does_not_change_movement` checks this bit for bit.

Programs also write console commands with `localcmd` and `stuffcmd`. `console.rs` runs the few that matter (`changelevel`, `fog`, `bf`, `menu_credits`) and ignores the others.

## Expansions

A campaign is a string: empty for the main game (`MAIN`), otherwise the `id` in `EXPANSIONS` (`campaign.rs`), so far only `mg3`. To support another one, add it there with its maps and a `marker`, a file that only it contains. Expansions need the rerelease and use its files where they have none of their own. They lie in `rerelease/<id>/` or in `quake-<id>.arq` beside the main game, for the app as well as in `gamedata/`.

The campaign is part of `Level` and of saved games. When the server names another one, `Game` changes its library and `Client` loads the pictures and sounds again. Saved games keep the format of version 1 at the beginning, so append new fields at the end and give them defaults.

`mg3` uses what the main game does not: BSP2, sky boxes (`gfx/env/*.tga`), textures with holes (names with `{`), transparent entities (`alpha`), fog that changes, and new weapons. `map.wgsl` must leave maps without these unchanged.

## Conventions

Opened from the Finder, the app has no terminal: `macos.rs` shows errors as dialogs and asks for a Quake folder or game file. `gamedata.rs` copies it, with the expansions beside it, to `gamedata` next to the settings, and only that place may ever be replaced or removed. Versions before 0.4 made a link there instead, which still works. The menu can change the copy while the app runs (`Client::change_data`). Files that only lie in iCloud are downloaded first (`fetch`). Opened `arquake://` links and `.arq` files arrive there as Apple events. The files that start the app come only while the event loop runs, and winit cannot run it twice, so without game data `FirstStart` in `app.rs` imports first and then plays in the same loop. It also finds `quake.arq` beside the app or on a mounted image named ARQuake, see `find_delivered`.

To try the first start, give the app another home: `open -n -a target/macos/ARQuake.app --env HOME=DIR`. If no copy is running, `open` without it uses the real settings.

`update.rs` offers releases from GitHub, `install.rs` puts one in the place of the installed app. It accepts only an app that fulfills the code signing requirement of the running one, so builds without a Developer ID cannot update themselves. Each release needs `arquake-VERSION.zip` with `ARQuake.app` inside, and betas a version such as `0.7.0-beta.1` and the pre-release mark. The cask says `auto_updates true`: Homebrew then compares the version inside the app, so the app must stay in its place and keep its name. Do not put betas into the cask.

Movement runs in fixed 13 ms commands, because the result depends on command length. Rendering interpolates between the last two positions. The view angles are applied every frame.

Colors blend without gamma correction, so use non-sRGB texture formats. Alpha in wall textures marks texels that ignore lighting.

Face light sizes in a BSP depend on how the map compiler rounded. The original maps need double precision, the rerelease maps single. `build_face` picks the size that fits the data.

## Game data (`gamedata/`)

Ignored by git and never to be committed. Expected layout: `gamedata/id1/` for the original and `gamedata/rerelease/id1/` for the 2021 rerelease, which is used if present. `ARQUAKE_DATA` points tests to another directory. The rerelease has no high-resolution wall textures: shared textures are identical to the original. It adds colored light, reworked geometry, fog and transparent liquids.

It also has detailed models (`.md5mesh`, `.md5anim`, skins as `.lmp`) beside most `.mdl` files, with the same frame numbers. `library.rs` shows them if they exist, the old ones otherwise: the original game and game files packed before version 0.5 have none. The `.mdl` still decides flags and frames. Ammo and health boxes are `.bsp` files with a detailed model of another name, see `BOXES`.

`arquake --pack FILE` writes one edition into a single file, `quake.arq` by convention, which `--basedir` accepts, too. It leaves out what the game never reads, so extend `is_needed` in `crates/client/src/pack.rs` when the game starts to read other files. Everything but music and the rerelease sounds must stay bit-identical, because server and client compare checksums of maps. Raise the number in `MAGIC` when the format changes.

Music lies in `music/` next to the pak files. The world entity of a map names its track in `sounds`, counted as on the CD, where track 1 was data. Collections that have a `track01` leave the data track out, so all their numbers are one lower.

## Reference source (`Quake/`)

`Quake/` is a clone of `https://github.com/id-Software/Quake.git`, ignored by git. Treat it as a read-only specification. On a fresh checkout, clone it into the project root.

- `QW/client/`: QuakeWorld client, plus code shared with the server (`pmove.c`, `pmovetst.c`, `net_chan.c`, `common.c`, `protocol.h`).
- `QW/server/`: QuakeWorld server and QuakeC VM (`pr_*.c`).
- `WinQuake/`: original Quake (NetQuake protocol and physics, single player). It has different movement code and a different progs interface. Do not take movement behavior from here.
- `qw-qc/` and `QW/progs/`: the QuakeWorld game code in QuakeC. They differ mainly in license headers and comments.
- `gl_*.c` files are the OpenGL renderer; `r_*.c` and `d_*.c` are the software renderer. The `.s`/`.asm` files are x86 versions of routines that mostly have C equivalents (see `nonintel.c`).

Format versions: BSP 29, alias model 6, progs 6, QuakeWorld protocol 28. The progs header CRC is 54730 for QuakeWorld and 5927 for Quake, so the two kinds of `progs.dat` are not interchangeable.

## QuakeWorld architecture

**Movement is shared code.** `PlayerMove()` in `pmove.c` is run by the server (`SV_RunCmd` in `sv_user.c`) and by client prediction (`CL_PredictUsercmd` in `cl_pred.c`). Both must produce the same result from the same state and `usercmd_t`, or the player sees prediction errors. The port needs one movement implementation used by both sides.

**Players are not simulated by the server tick.** `SV_Physics` skips client entities. Each player advances when their command packets arrive, by the `msec` in each command. Other entities advance in `SV_Physics`, at intervals bounded by `sv_mintic` (0.03) and `sv_maxtic` (0.1).

**Prediction.** The client keeps the last 64 frames (`UPDATE_BACKUP`), starts from the last state the server acknowledged, and replays the newer commands. Every move packet carries the current command and the two before it to cover packet loss. Entity updates are delta compressed against an earlier acknowledged frame.

**Game logic is in QuakeC.** Weapons, damage, items and triggers live in `progs.dat`. The server calls into it around each player command (`PlayerPreThink`, touch functions, `PlayerPostThink`).

## Movement details that must be preserved

These look like bugs or cleanup candidates, but they define how the game feels:

- **Air steering:** `PM_AirAccelerate` caps `wishspeed` at 30 only when computing `addspeed`. `accelspeed` uses the uncapped `wishspeed`. This asymmetry is what allows air strafing.
- **`sv_airaccelerate` is unused:** `PM_AirMove` passes `movevars.accelerate` (10) to `PM_AirAccelerate`. The `airaccelerate` value (0.7) is sent over the network but never read by the movement code.
- **No horizontal speed cap:** `maxspeed` limits `wishspeed`, not velocity. Do not clamp velocity.
- **Bunny hopping depends on call order:** in `PlayerMove`, `JumpButton` runs before `PM_Friction` and clears `onground`, so a jump on the landing frame skips ground friction.
- **Jump adds to vertical velocity** (`+= 270`), and requires releasing the button between jumps (`oldbuttons`).
- **Ground check:** upward velocity above 180 always means airborne. Otherwise the surface normal Z must be at least 0.7.
- **Edge friction:** ground friction doubles when the space ahead of the player is a dropoff.
- **Command splitting:** commands over 50 ms are split into two halves with integer division, on both client and server.
- **`NudgePosition`:** the snap to 1/8 unit at the top has no effect, because the loop below overwrites it from the saved position.

Defaults come from the cvars in `sv_phys.c`: gravity 800, stopspeed 100, maxspeed 320, accelerate 10, friction 4, waterfriction 4. The commented-out `PM_*` constants in `pmove.c` list different friction values and are not the defaults.

Movement state is `f32`. In this code, `mul_add`, reordered SIMD sums and replacing `f64` intermediates with `f32` change rounding and can make client and server diverge. The C code is compiled with `-ffp-contract=off` for the same reason: Clang fuses multiply-adds on ARM by default.

## Licensing

The Quake source is GPL v2 or later, and a port derived from it must be distributed under compatible terms. The game data (`pak` files) is still copyrighted, is not in this repository, and must not be committed.
