# arquake

A modern port of the Quake engine to Rust. macOS and Apple Silicon first.

Player movement is the original QuakeWorld physics, air steering and bunny
hopping included. It is tested to match the original C code bit for bit.

**Status:** single player works: monsters, weapons,
items, doors, lifts and level changes, driven by the original QuakeC game code.
Sound, particles, sprites, menus, saved games and networking are not there yet.

## Run

You need Rust and the data files of a Quake copy you own. Put the pak files
here:

```
gamedata/id1/              original
gamedata/rerelease/id1/    2021 rerelease, used if present
```

Then:

```sh
cargo run --release
cargo run --release -- --map start --skill 2
cargo run --release -- --help
```

| Key | Action |
| --- | --- |
| WASD, mouse | move, look |
| Left mouse button | attack |
| 1 to 8, wheel | choose a weapon |
| Space | jump, swim up |
| C | sink in water |
| F | fly through walls |
| V | speed display |
| R | restart the level |
| F11 | fullscreen |
| Esc | quit |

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
