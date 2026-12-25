# arquake

A modern port of the Quake engine to Rust. macOS and Apple Silicon first.

Player movement is the original QuakeWorld physics, air steering and bunny
hopping included. It is tested to match the original C code bit for bit.

**Status:** single player, cooperative play and deathmatch work, driven by the
original QuakeC game code, with sound, effects, menus and saved games. Players
can join over the local network. Playing over the internet is not there yet.

## Install

On a Mac with Apple Silicon and macOS 14.2 or later:

```sh
brew install --cask spilikin/tap/arquake
```

You also need the data files of a Quake copy you own. The app asks for their
folder when you open it for the first time.

## Build and run

You need Rust. Put the pak files here:

```
gamedata/id1/              original
gamedata/rerelease/id1/    2021 rerelease, used if present
```

Music is played if a `music` directory lies next to the pak files, with
`track02.ogg` or `track02.mp3` and so on.

Then:

```sh
cargo run --release                             # starts with the menu
cargo run --release -- --map e1m1 --skill 2     # starts a level
cargo run --release -- --help
```

| Key | Action |
| --- | --- |
| WASD, mouse | move, look |
| Left mouse button | attack |
| 1 to 8, wheel | choose a weapon |
| Space | jump, swim up |
| C | sink in water |
| Shift | walk |
| Tab | scores |
| T | chat |
| F6, F9 | quick save, quick load |
| F | fly through walls (single player) |
| R | restart the level (single player) |
| V | speed display |
| F11 | fullscreen |
| Esc | menu |

All keys except F11 and Esc can be changed in the menu. Settings and saved
games are kept in `~/Library/Application Support/arquake`.

## Play together

One player hosts, in the menu or with

```sh
cargo run --release -- --host                    # cooperative
cargo run --release -- --host --deathmatch --map dm4
cargo run --release -- --dedicated --map start   # server only
```

The others join with `--join ADDRESS` or in the menu. Everybody needs the same
map files. The connection uses UDP port 27500 and is not encrypted, so keep it
to networks you trust.

## Test

```sh
cargo test --workspace
cargo test --workspace -- --include-ignored   # needs the game data
```

The comparison with the original needs its source:

```sh
git clone https://github.com/id-Software/Quake.git
```

## License

GPL-2.0-or-later. Derived from the Quake source code, Copyright (C) 1996-1997
Id Software, Inc. The game data is not included.

---

Made with [Claude](https://claude.com/claude-code), Christmas 2026 🎄
